//! Which overlay a pointer is on: column bodies picked with the same zero
//! baseline and body width as painting, lines by the segments the renderer
//! joins.
use quantick_indicators::PlotStyle;

use super::{IndicatorView, IndicatorViews};
use crate::indicator_session::SlotId;

/// Wide column bodies occupy this fraction of the candle width.
pub const COLUMNS_WIDTH_FRAC: f32 = 0.8;

/// How near an overlay's plotted line a double click has to land to be read as
/// a click on *that line* rather than on the chart behind it.
///
/// The same order as the drawings' own pick tolerance, and for the same
/// reason: a one-pixel line needs a grab band wider than itself or it can only
/// be hit by luck. Kept modest so that a double click in open chart still means
/// "back to the live edge" — the gesture only changes meaning where a curve
/// actually is.
pub const PLOT_PICK_TOLERANCE_PX: f32 = 5.0;

/// Visible geometry supplied by the last painted projection.
pub struct ColumnPick {
    pub visible: std::ops::Range<usize>,
    pub partial_slot: Option<usize>,
    pub candle_width: f32,
    pub pointer: (f32, f32),
}

impl IndicatorView {
    /// `None` leaves non-column plots to their existing line picker. Columns
    /// return a body hit, never a segment connecting adjacent column tops.
    pub fn column_hit(
        &self,
        index: usize,
        pick: &ColumnPick,
        x: impl Fn(usize) -> f32,
        y: impl Fn(f64) -> f32,
    ) -> Option<bool> {
        if self.descriptor.plots.get(index)?.style != PlotStyle::Columns {
            return None;
        }
        if self.hidden || !self.plot_style(index)?.visible {
            return Some(false);
        }
        let Some(column) = self.columns.get(index) else {
            return Some(false);
        };
        let preview = pick
            .partial_slot
            .filter(|slot| *slot == column.len() && pick.visible.contains(slot))
            .and_then(|slot| Some((slot, *self.preview.as_ref()?.values.get(index)?)));
        let half = (pick.candle_width * COLUMNS_WIDTH_FRAC / 2.0).max(0.5);
        let zero = y(0.0);
        let mut cells = (pick.visible.start..pick.visible.end.min(column.len()))
            .map(|row| (row, column[row]))
            .chain(preview);
        Some(cells.any(|(row, value)| {
            let top = y(value);
            value.is_finite()
                && top.is_finite()
                && zero.is_finite()
                && (pick.pointer.0 - x(row)).abs() <= half
                && pick.pointer.1 >= top.min(zero)
                && pick.pointer.1 <= top.max(zero)
        }))
    }
}

impl IndicatorViews {
    /// Which visible overlay's plotted geometry `pick.pointer` sits on: a
    /// column body outright, else the nearest line segment within
    /// [`PLOT_PICK_TOLERANCE_PX`]. `x` places a row, `price_y` a value on the
    /// price axis; an overlay with its own bottom scale maps through that,
    /// laid between `top` and `bottom`. The resolved style decides, so a plot
    /// switched off is not picked where it is no longer drawn.
    ///
    /// Bounded by the visible bars of each overlay's plots, the span the
    /// renderer already walks every frame.
    pub fn overlay_plot_at(
        &self,
        pick: &ColumnPick,
        x: impl Fn(usize) -> f32,
        price_y: impl Fn(f64) -> f32,
        (top, bottom): (f32, f32),
    ) -> Option<SlotId> {
        let (start, end) = (pick.visible.start, pick.visible.end);
        let mut best: Option<(f32, SlotId)> = None;
        for view in self.visible_overlays() {
            let independent = view.bottom_scale(start, end, pick.partial_slot, top, bottom);
            let y = |value| independent.map_or_else(|| price_y(value), |scale| scale.y(value));
            for index in 0..view.descriptor.plots.len() {
                if let Some(hit) = view.column_hit(index, pick, &x, y) {
                    if hit && best.is_none_or(|(distance, _)| distance > 0.0) {
                        best = Some((0.0, view.slot));
                    }
                    continue;
                }
                let Some(resolved) = view.plot_style(index) else {
                    continue;
                };
                if !resolved.visible {
                    continue;
                }
                let Some(column) = view.columns.get(index) else {
                    continue;
                };
                // The segments the renderer joins, tested as segments: at a
                // wide zoom a fast series climbs further between two bars than
                // any point tolerance would forgive, and a line you can only
                // grab directly over a bar is a line that ignores most clicks.
                // A window scrolled past this plot's rows holds none of it.
                let stop = end.min(column.len());
                if start >= stop {
                    continue;
                }
                let mut previous: Option<(f32, f32)> = None;
                for (row, value) in column[start..stop].iter().copied().enumerate() {
                    let row = row + start;
                    if value.is_nan() {
                        previous = None;
                        continue;
                    }
                    let point = (x(row), y(value));
                    if let Some(from) = previous {
                        let distance = distance_to_segment(pick.pointer, from, point);
                        if distance <= PLOT_PICK_TOLERANCE_PX
                            && best.is_none_or(|(closest, _)| distance < closest)
                        {
                            best = Some((distance, view.slot));
                        }
                    }
                    previous = Some(point);
                }
            }
        }
        best.map(|(_, slot)| slot)
    }
}

/// The distance from `position` to the segment `start`–`end`, in the same
/// f32 steps as the drawings' own segment pick, which chart cannot import.
fn distance_to_segment(position: (f32, f32), start: (f32, f32), end: (f32, f32)) -> f32 {
    let segment = (end.0 - start.0, end.1 - start.1);
    let length_sq = segment.0 * segment.0 + segment.1 * segment.1;
    if length_sq <= f32::EPSILON {
        return (position.0 - start.0).hypot(position.1 - start.1);
    }
    let along = (position.0 - start.0) * segment.0 + (position.1 - start.1) * segment.1;
    let projection = (along / length_sq).clamp(0.0, 1.0);
    let foot = (
        start.0 + segment.0 * projection,
        start.1 + segment.1 * projection,
    );
    (position.0 - foot.0).hypot(position.1 - foot.1)
}

#[cfg(test)]
#[path = "column_hit_tests.rs"]
mod tests;
