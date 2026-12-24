//! A frame's book moved, at paint, from the market coordinates it was placed
//! on to the clock and the price axis painted now.
//!
//! Lane cells, gaps and reductions hold normalized x on the lane window they
//! were projected for ([`HeatmapProjection::lane_ms`]); cells, gaps,
//! reductions and the best bid and ask hold normalized y on the price window
//! they were projected for ([`HeatmapProjection::price_window`]). The dots and
//! bubbles are placed on the tape's clock and the current axis every frame.
//! The painter and the pointer map the first onto the second through this one
//! transform, so every layer lands on the same time and price in the same
//! frame. Lane fractions are linear in market time and normalized y in price,
//! so both maps are affine; bars are not touched.
use std::borrow::Cow;

use super::{BboPath, GapPrimitive, HeatmapCell, HeatmapProjection, PriceWindow};
use crate::LiveEdge;

/// The affine maps from where a frame's book was placed to where it is
/// painted now: lane fractions on the projected window onto the current one,
/// over a frame of `regions` slots whose last is the lane, and normalized y on
/// the projected price window onto the current axis. Each half is the
/// identity when nothing moved on its axis ([`Self::IDENTITY`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MarketTransform {
    time: Option<TimeMap>,
    price: Option<PriceMap>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TimeMap {
    scale: f64,
    offset: f64,
    regions: f64,
    /// Lane fractions of the current window every cell's lead span is cut
    /// to: a held tape's book, read beyond the lead it shows
    /// ([`MarketTransform::held`]).
    clip: Option<(f64, f64)>,
    /// Normalized x of the live edge the frame was placed at, while its book
    /// is still carried there ([`MarketTransform::carrying_to_now`]).
    now_x: Option<f64>,
    /// The forming bar's slot, which stretches with the clock.
    forming: Option<Forming>,
}

/// The forming bar's slot, the one left of the lane, on the clock painted
/// now: it runs from the bar's open to the later of its close and the live
/// edge, so what was placed in it stretches with the clock, and what leaves
/// the lane's window lands in it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Forming {
    /// A fraction of the slot as placed, on the slot now.
    slot_scale: f64,
    /// A lane fraction on the current window, as a fraction of the slot now:
    /// `offset + fraction * scale`.
    lane_offset: f64,
    lane_scale: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PriceMap {
    scale: f64,
    offset: f64,
}

impl MarketTransform {
    /// Paints everything where it was placed.
    pub const IDENTITY: Self = Self {
        time: None,
        price: None,
    };

    /// From where `projection`'s lane was placed onto the lane ending at
    /// `edge`, and from its price window onto `axis`, a `(low, high)` range.
    /// Each half stays the identity when either side of it is unknown,
    /// degenerate or the same.
    #[must_use]
    pub fn between(
        projection: &HeatmapProjection,
        edge: Option<LiveEdge>,
        regions: usize,
        axis: Option<(f64, f64)>,
    ) -> Self {
        let time = Self::on_clock(projection, edge, regions);
        match axis {
            Some(axis) => time.onto_axis(projection, axis),
            None => time,
        }
    }

    /// The time half alone: from where `projection`'s lane was placed onto
    /// the lane ending at `edge`.
    #[must_use]
    pub fn on_clock(
        projection: &HeatmapProjection,
        edge: Option<LiveEdge>,
        regions: usize,
    ) -> Self {
        let time = projection
            .lane_ms
            .zip(edge)
            .and_then(|((start, end), edge)| {
                let now_start = edge.now_ms.saturating_sub(edge.window_ms.max(1));
                let window = (edge.now_ms - now_start) as f64;
                ((start, end) != (now_start, edge.now_ms) && regions > 0 && end > start).then(
                    || TimeMap {
                        scale: (end - start) as f64 / window,
                        offset: (start - now_start) as f64 / window,
                        regions: regions as f64,
                        clip: None,
                        now_x: None,
                        forming: projection.forming_ms.filter(|_| regions > 1).and_then(
                            |(open, placed_end)| {
                                let span = (placed_end.max(edge.now_ms) - open) as f64;
                                (placed_end > open).then(|| Forming {
                                    slot_scale: (placed_end - open) as f64 / span,
                                    lane_offset: (now_start - open) as f64 / span,
                                    lane_scale: window / span,
                                })
                            },
                        ),
                    },
                )
            });
        Self { time, price: None }
    }

    /// From cells placed on the lane window `reference`, `(start, end)`,
    /// onto the window of `window_ms` ending at `end_ms`, each cell's span
    /// cut to `clip`, lane fractions of that window: a held tape's book,
    /// placed once and moved by every pan. A time half even onto `reference`
    /// itself, so the cut always holds; the identity for no regions or an
    /// empty reference.
    #[must_use]
    pub fn held(
        reference: (i64, i64),
        (end_ms, window_ms): (i64, i64),
        regions: usize,
        clip: (f64, f64),
    ) -> Self {
        let (start, end) = reference;
        let window = window_ms.max(1) as f64;
        let now_start = end_ms.saturating_sub(window_ms.max(1));
        let time = (regions > 0 && end > start).then(|| TimeMap {
            scale: (end - start) as f64 / window,
            offset: (start - now_start) as f64 / window,
            regions: regions as f64,
            clip: Some(clip),
            now_x: None,
            forming: None,
        });
        Self { time, price: None }
    }

    /// The same time half, with the price half from `projection`'s price
    /// window onto `axis`, a `(low, high)` range; the identity there when
    /// either is unknown, degenerate or they are the same.
    #[must_use]
    pub fn onto_axis(self, projection: &HeatmapProjection, axis: (f64, f64)) -> Self {
        self.onto_axis_from(projection.price_window, axis)
    }

    /// [`Self::onto_axis`] from rows placed on `window`, for bands kept
    /// apart from their projection.
    #[must_use]
    pub fn onto_axis_from(self, window: Option<PriceWindow>, axis: (f64, f64)) -> Self {
        let price = window.and_then(|built| {
            let (low, high) = (decimal_f64(built.low)?, decimal_f64(built.high)?);
            let span = axis.1 - axis.0;
            let map = PriceMap {
                scale: (high - low) / span,
                offset: (axis.1 - high) / span,
            };
            let identity = map.scale == 1.0 && map.offset == 0.0;
            (span.is_finite() && span > 0.0 && map.offset.is_finite() && !identity).then_some(map)
        });
        Self { price, ..self }
    }

    /// The same time half, carrying what reached `projection`'s live edge to
    /// the edge painted now: the carried book and the current rows run to
    /// NOW, wherever the frame was built
    /// ([`HeatmapProjection::live_now_x`]). A frame the clock alone moved is
    /// then the frame a build at NOW places; the engine answers such a
    /// request with it instead of building again.
    #[must_use]
    pub fn carrying_to_now(self, projection: &HeatmapProjection) -> Self {
        let time = self.time.map(|time| TimeMap {
            now_x: projection.live_now_x.filter(|_| time.clip.is_none()),
            ..time
        });
        Self { time, ..self }
    }

    /// `paths` with each carried line's end at the frame's live edge moved
    /// to where it lands on NOW ([`Self::carrying_to_now`]); borrowed when
    /// none is.
    #[must_use]
    pub fn carried_paths(self, paths: &[BboPath]) -> Cow<'_, [BboPath]> {
        let Some((time, now_x)) = self.time.and_then(|time| Some((time, time.now_x?))) else {
            return Cow::Borrowed(paths);
        };
        let at_now = |path: &BboPath| path.carried && path.points.iter().any(|p| p[0] == now_x);
        if !paths.iter().any(at_now) {
            return Cow::Borrowed(paths);
        }
        // The x placed on the frame's own window that this map puts on NOW.
        let now = (time.regions - 1.0 + (1.0 - time.offset) / time.scale) / time.regions;
        Cow::Owned(
            paths
                .iter()
                .map(|path| {
                    let mut path = path.clone();
                    if path.carried {
                        for point in &mut path.points {
                            if point[0] == now_x {
                                point[0] = now;
                            }
                        }
                    }
                    path
                })
                .collect(),
        )
    }

    /// The same time half, painting every row where it was placed.
    #[must_use]
    pub fn time_only(self) -> Self {
        Self {
            price: None,
            ..self
        }
    }

    /// The same price half, painting every cell where it was placed.
    #[must_use]
    pub fn price_only(self) -> Self {
        Self { time: None, ..self }
    }

    /// Whether a zoom-out opened a stretch before the live lane placed
    /// ([`Self::before_opening`]).
    #[must_use]
    pub fn opens_before(self) -> bool {
        self.time.is_some_and(TimeMap::opened)
    }

    /// Whether the time half moves anything.
    #[must_use]
    pub fn moves_time(self) -> bool {
        self.time.is_some()
    }

    /// Normalized `y` on the projected window, on the current axis. Not
    /// clamped: a row the pan moved off the axis is clipped by the painter.
    #[must_use]
    pub fn y(self, y: f64) -> f64 {
        self.price.map_or(y, |map| y * map.scale + map.offset)
    }

    /// A lane fraction (zero the opening, one NOW) on the current window.
    #[must_use]
    pub fn fraction(self, fraction: f64) -> f64 {
        self.time.map_or(fraction, |time| time.fraction(fraction))
    }

    /// A reduction's `x`: in the forming bar's slot once it left the lane's
    /// window, stretched with it there; `None` once it left both.
    #[must_use]
    pub fn point(self, x: f64) -> Option<f64> {
        let Some(time) = self.time else {
            return Some(x);
        };
        let slot = |fraction: f64| (time.regions - 2.0 + fraction) / time.regions;
        // A reduction at the lane's very opening stays in it: the map's own
        // rounding must not move it into the slot before.
        let in_lane = -LANE_EDGE_TOLERANCE..=1.0 + LANE_EDGE_TOLERANCE;
        match (time.lane_fraction(x), time.forming) {
            (Some(fraction), _) if in_lane.contains(&fraction) => Some(time.x(fraction)),
            (Some(fraction), Some(forming)) => {
                let fraction = forming.lane_offset + fraction * forming.lane_scale;
                (fraction >= 0.0).then(|| slot(fraction.min(1.0)))
            }
            (Some(_), None) => None,
            (None, Some(forming)) if x * time.regions >= time.regions - 2.0 => Some(slot(
                (x * time.regions - (time.regions - 2.0)) * forming.slot_scale,
            )),
            (None, _) => Some(x),
        }
    }

    /// A line vertex's `x` on the current window, not cut to the lane: a
    /// stepped line keeps its run into the opening, which the painter clips.
    #[must_use]
    pub fn line_x(self, x: f64) -> f64 {
        self.time.map_or(x, |time| {
            time.lane_fraction(x)
                .map_or(x, |fraction| (time.regions - 1.0 + fraction) / time.regions)
        })
    }

    /// `cell` on the current window, borrowed when the time half moves
    /// nothing; `None` once it left the lane's, or the cut ([`Self::held`])
    /// left it no span. The current book keeps its row: it is carried to NOW
    /// wherever it starts. Its `y` stays where it was placed: [`Self::y`]
    /// maps it.
    #[must_use]
    pub fn cell(self, cell: &HeatmapCell) -> Option<Cow<'_, HeatmapCell>> {
        self.cell_on(cell, false)
    }

    /// [`Self::cell`] on a tape that has an inset beside its lane when
    /// `inset`: what the clock or a zoom-in moved past a live lane's opening
    /// reaches into it ([`HeatmapCell::lead_span`]), which would otherwise
    /// stay bare until the worker reads its lead.
    #[must_use]
    pub fn cell_on(self, cell: &HeatmapCell, inset: bool) -> Option<Cow<'_, HeatmapCell>> {
        let Some(time) = self.time else {
            return Some(Cow::Borrowed(cell));
        };
        let to_now = |x: f64| (cell.carried || cell.current_book) && time.now_x == Some(x);
        let pinned = (to_now(cell.x0), to_now(cell.x1));
        let spilled = inset.then(|| time.spilled(cell, pinned.1)).flatten();
        let (x0, x1, lead_span) = time.interval(
            (cell.x0, cell.x1),
            cell.lead_span,
            cell.current_book || spilled.is_some(),
            pinned,
        )?;
        let lead_span = spilled.or(lead_span);
        let lead_span = match (time.clip, lead_span) {
            (Some((low, high)), Some((from, to))) => {
                let cut = (from.max(low), to.min(high));
                if cut.1 <= cut.0 {
                    return None;
                }
                Some(cut)
            }
            (_, lead_span) => lead_span,
        };
        Some(Cow::Owned(HeatmapCell {
            x0,
            x1,
            lead_span: time.held_lead(lead_span),
            ..cell.clone()
        }))
    }

    /// The stretch a zoom-out opened before the window a live lane was placed
    /// on, wearing `cell` carried back over it until the worker reads its
    /// book. `read_from` is the placed lane fraction the frame's bands begin
    /// at, below zero with a lead, whose bands already cover up to the
    /// opening. `None` when no such stretch is open, `cell` does not start at the
    /// placed opening, or the book is a held tape's, which carries its own
    /// edges.
    #[must_use]
    pub fn before_opening(self, cell: &HeatmapCell, read_from: f64) -> Option<HeatmapCell> {
        let time = self.time.filter(|time| time.opened())?;
        let to = time.fraction(read_from.min(0.0));
        (cell.lead_span.is_none() && cell.x1 > cell.x0 && time.at_opening(cell.x0)).then(|| {
            HeatmapCell {
                current_book: false,
                lead_span: Some((f64::NEG_INFINITY, to)),
                ..cell.carried_over((time.x(0.0), time.x(to)))
            }
        })
    }

    /// `gap` on the current window, copied only when it moved; `None` once it
    /// left the lane's. One at the opening the window was placed on reaches
    /// back over what a zoom-out opened before it: no book was there either.
    #[must_use]
    pub fn gap(self, gap: Cow<'_, GapPrimitive>) -> Option<Cow<'_, GapPrimitive>> {
        let Some(time) = self.time else {
            return Some(gap);
        };
        let (x0, x1, lead_span) =
            time.interval((gap.x0, gap.x1), gap.lead_span, false, (false, false))?;
        let x0 = if time.opened() && gap.x1 > gap.x0 && time.at_opening(gap.x0) {
            time.x(0.0)
        } else {
            x0
        };
        let moved @ (x0, x1, lead_span) = (x0, x1, time.held_lead(lead_span));
        if moved == (gap.x0, gap.x1, gap.lead_span) {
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

impl TimeMap {
    fn fraction(self, fraction: f64) -> f64 {
        fraction * self.scale + self.offset
    }

    /// The span of a live lane's band that now starts before the opening. A
    /// current row that fills the lane runs on over the inset past NOW too.
    fn spilled(self, cell: &HeatmapCell, to_now: bool) -> Option<(f64, f64)> {
        if self.clip.is_some() || cell.lead_span.is_some() || cell.x1 <= cell.x0 {
            return None;
        }
        let from = self.lane_fraction(cell.x0).filter(|from| *from < 0.0)?;
        let to = self.fraction(cell.x1 * self.regions - (self.regions - 1.0));
        Some(match (cell.current_book, to_now) {
            (true, _) => (from, f64::INFINITY),
            (false, true) => (from, 1.0),
            (false, false) => (from, to),
        })
    }

    /// Whether a live lane's window now opens before the one placed.
    fn opened(self) -> bool {
        self.clip.is_none() && self.offset > 0.0
    }

    /// Whether normalized `x` stands at the opening of the window placed.
    fn at_opening(self, x: f64) -> bool {
        (x * self.regions - (self.regions - 1.0)).abs() <= LANE_EDGE_TOLERANCE
    }

    /// Normalized `x` as a lane fraction on the current window; `None` for a
    /// bar's, left of the lane. A held book ([`MarketTransform::held`]) has
    /// no bars: left of the opening is its lane before the reference window.
    fn lane_fraction(self, x: f64) -> Option<f64> {
        let opening = self.regions - 1.0;
        (self.clip.is_some() || x * self.regions >= opening)
            .then(|| self.fraction(x * self.regions - opening))
    }

    /// A lane fraction back to normalized x, cut to the lane.
    fn x(self, fraction: f64) -> f64 {
        (self.regions - 1.0 + fraction.clamp(0.0, 1.0)) / self.regions
    }

    /// `(x0, x1)` and the lead span of an interval on the current window: a
    /// bar's, one starting left of the lane, as it is; `None` once a lane run
    /// with a width has none left, unless `keep`.
    /// An end `pinned` lands on NOW ([`MarketTransform::carrying_to_now`]).
    fn interval(
        self,
        (x0, x1): (f64, f64),
        lead: Option<(f64, f64)>,
        keep: bool,
        pinned: (bool, bool),
    ) -> Option<Span> {
        let Some(from) = self.lane_fraction(x0) else {
            return Some((x0, x1, lead));
        };
        let from = if pinned.0 { 1.0 } else { from };
        let lead = lead.map(|(from, to)| (self.fraction(from), self.fraction(to)));
        let to = if pinned.1 {
            1.0
        } else {
            self.fraction(x1 * self.regions - (self.regions - 1.0))
        };
        let (left, right) = (self.x(from), self.x(to));
        (keep || lead.is_some() || right > left || x1 <= x0).then_some((left, right, lead))
    }

    /// A held book's span ([`MarketTransform::held`]) on the current window:
    /// kept only where it reaches an inset; inside the window `x0..x1` places
    /// it, as the window's own pieces are, with or without insets.
    fn held_lead(self, lead_span: Option<(f64, f64)>) -> Option<(f64, f64)> {
        match self.clip {
            Some(_) => lead_span.filter(|&(from, to)| from < 0.0 || to > 1.0),
            None => lead_span,
        }
    }
}

/// How far past a lane edge, as a lane fraction, the affine map's rounding
/// may put a reduction placed on it: a billionth of the window.
const LANE_EDGE_TOLERANCE: f64 = 1e-9;

/// Normalized `x0`, `x1` and a lead span.
type Span = (f64, f64, Option<(f64, f64)>);

fn decimal_f64(value: rust_decimal::Decimal) -> Option<f64> {
    rust_decimal::prelude::ToPrimitive::to_f64(&value)
}

#[cfg(test)]
#[path = "market_transform_tests.rs"]
mod tests;
