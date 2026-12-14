//! The lane's book moved onto the tape's clock between projections.
//!
//! Lane cells, gaps and reductions hold normalized x on the window they were
//! projected for ([`HeatmapProjection::lane_ms`]); the dots are placed on the
//! tape's clock every frame. The painter maps the first onto the second, so a
//! zoom or a running clock moves every layer in the same frame. Lane fractions
//! are linear in market time, so the map is affine; bars are not touched.
use std::borrow::Cow;

use super::{GapPrimitive, HeatmapCell, HeatmapProjection};
use crate::LiveEdge;

/// The affine map from lane fractions on the projected window to fractions on
/// the current one, over a frame of `regions` slots whose last is the lane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaneShift {
    scale: f64,
    offset: f64,
    regions: f64,
}

impl LaneShift {
    /// The shift from where `projection`'s lane was placed to the lane ending
    /// at `edge`; `None` when either is unknown or they are the same window.
    #[must_use]
    pub fn between(
        projection: &HeatmapProjection,
        edge: Option<LiveEdge>,
        regions: usize,
    ) -> Option<Self> {
        let (start, end) = projection.lane_ms?;
        let edge = edge?;
        let now_start = edge.now_ms.saturating_sub(edge.window_ms.max(1));
        let window = (edge.now_ms - now_start) as f64;
        ((start, end) != (now_start, edge.now_ms) && regions > 0 && end > start).then(|| Self {
            scale: (end - start) as f64 / window,
            offset: (start - now_start) as f64 / window,
            regions: regions as f64,
        })
    }

    /// A lane fraction (zero the opening, one NOW) on the current window.
    #[must_use]
    pub fn fraction(self, fraction: f64) -> f64 {
        fraction * self.scale + self.offset
    }

    fn lane_x0(self) -> f64 {
        (self.regions - 1.0) / self.regions
    }

    /// Normalized `x` on the current window, cut to the lane: a bar's `x` as
    /// it is.
    fn x(self, x: f64) -> f64 {
        let lane_x0 = self.lane_x0();
        let shifted = (self.regions - 1.0 + self.fraction(x * self.regions - (self.regions - 1.0)))
            / self.regions;
        shifted.clamp(lane_x0, 1.0)
    }

    /// A reduction's `x`: `None` once it left the lane's window.
    #[must_use]
    pub fn point(self, x: f64) -> Option<f64> {
        if x < self.lane_x0() {
            return Some(x);
        }
        let fraction = self.fraction(x * self.regions - (self.regions - 1.0));
        (0.0..=1.0).contains(&fraction).then(|| self.x(x))
    }

    /// `(x0, x1)` and the lead span of a lane interval on the current window;
    /// `None` once a run with a width has none left in it, unless `keep`. A bar
    /// interval, one starting left of the lane, is kept as it is.
    fn interval(
        self,
        (x0, x1): (f64, f64),
        lead_span: Option<(f64, f64)>,
        keep: bool,
    ) -> Option<(f64, f64, Option<(f64, f64)>)> {
        if x0 < self.lane_x0() {
            return Some((x0, x1, lead_span));
        }
        let lead_span = lead_span.map(|(from, to)| (self.fraction(from), self.fraction(to)));
        let (left, right) = (self.x(x0), self.x(x1));
        (keep || lead_span.is_some() || right > left || x1 <= x0)
            .then_some((left, right, lead_span))
    }

    /// `cell` on the current window; `None` once it left the lane's. The
    /// current book keeps its row: it is carried to NOW wherever it starts.
    #[must_use]
    pub fn cell(self, cell: &HeatmapCell) -> Option<HeatmapCell> {
        let (x0, x1, lead_span) =
            self.interval((cell.x0, cell.x1), cell.lead_span, cell.current_book)?;
        Some(HeatmapCell {
            x0,
            x1,
            lead_span,
            ..cell.clone()
        })
    }

    /// `gap` on the current window; `None` once it left the lane's.
    #[must_use]
    pub fn gap(self, gap: Cow<'_, GapPrimitive>) -> Option<Cow<'_, GapPrimitive>> {
        let (x0, x1, lead_span) = self.interval((gap.x0, gap.x1), gap.lead_span, false)?;
        if (x0, x1, lead_span) == (gap.x0, gap.x1, gap.lead_span) {
            return Some(gap);
        }
        Some(Cow::Owned(GapPrimitive {
            x0,
            x1,
            lead_span,
            ..gap.into_owned()
        }))
    }
}

#[cfg(test)]
#[path = "lane_shift_tests.rs"]
mod tests;
