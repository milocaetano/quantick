//! The pane's horizontal split, resolved in one place: where the tape's
//! divider stands, where the candles stop, the live strip's column on the
//! trail and the history pane left of them.
//!
//! The candles' right edge has two writers, the lane's clearance and the
//! trail's strip; [`resolve`] applies them in that order, so no caller has to.

use quantick_orderflow::{LaneSide, LaneView, LiveLaneStyle};

use crate::flow_band::trail_strip;
use crate::flow_geometry::{FlowRect, lane_divider_x};
use crate::geometry::PriceScale;
use crate::price_axis_fit::tape_only_candles_px;

/// One frame's split of the chart rect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaneSplit {
    /// Where the history pane ends and the tape begins; `None` without a tape.
    pub lane_divider_x: Option<f32>,
    /// The candles' right edge; `None` keeps the chart's own.
    pub candles_right: Option<f32>,
    /// The live strip on the trail beside the tape, down to the time strip.
    pub live_strip: Option<FlowRect>,
    /// The candles' pane: the chart up to [`Self::candles_right`].
    pub history: FlowRect,
}

/// The view the plot is carved for: the committed one while a close is only previewed.
#[must_use]
pub fn plot_lane_view(lane: &LiveLaneStyle) -> LaneView {
    lane.drag_close.map_or(lane.shown_view(), |_| lane.view())
}

/// The split of `chart` for a pane with `lane`, or none, and a live strip
/// `live_strip_px` wide reaching down to `strip_top`.
///
/// The candles first keep clear of the lane; beside the tape the trail's strip
/// then stops them at its left edge.
#[must_use]
pub fn resolve(
    chart: FlowRect,
    strip_top: f32,
    lane: Option<&LiveLaneStyle>,
    live_strip_px: f32,
) -> PaneSplit {
    let divider = divider(chart, lane);
    let mut candles_right = divider;
    let trail = trail_strip(lane.map(plot_lane_view), chart.left, divider, live_strip_px);
    let live_strip = trail.map(|(left, right)| {
        candles_right = Some(left);
        FlowRect {
            left,
            top: chart.top,
            right,
            bottom: strip_top,
        }
    });
    PaneSplit {
        lane_divider_x: divider,
        candles_right,
        live_strip,
        history: chart.with_right(candles_right.unwrap_or(chart.right)),
    }
}

/// Where the tape's divider stands on `chart` for `lane`; `None` without a tape.
#[must_use]
pub fn divider(chart: FlowRect, lane: Option<&LiveLaneStyle>) -> Option<f32> {
    let lane = lane?;
    // A drag showing the tape closed still holds its divider, at the edge.
    let held = lane.drag_close.is_some() && lane.shown_view() == LaneView::CandlesOnly;
    let width = lane.resolved_width_px(chart.width());
    lane_divider_x(chart, width).or_else(|| held.then_some(chart.right))
}

/// The side of `chart` a point stands on, `None` outside it: the one rule for
/// whose price axis a pointer reads. The tape starts on the published
/// `divider` itself, and `tape_only` is the tape everywhere.
#[must_use]
pub fn side_at(
    chart: FlowRect,
    tape_only: bool,
    divider: Option<f32>,
    [x, y]: [f32; 2],
) -> Option<LaneSide> {
    let inside = chart.left <= x && x <= chart.right && chart.top <= y && y <= chart.bottom;
    let tape = tape_only || divider.is_some_and(|divider| x >= divider);
    inside.then_some(if tape {
        LaneSide::Tape
    } else {
        LaneSide::Trail
    })
}

/// One stretch of the pane and the price scale every mark in it stands on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkSpan {
    pub clip: FlowRect,
    pub scale: PriceScale,
    /// The scale under the price tags: the gutter's, or beside a closed axis
    /// the one of the side they stand in.
    pub tags: PriceScale,
    /// Whether this stretch holds the price tags (the gutter while open, the
    /// tape while closed beside a seam, or the sole stretch without a seam).
    pub tags_here: bool,
}

/// The scale under the price tags: the gutter's, or beside a closed axis with
/// a tape on screen, the tape's own where the tags stand.
#[must_use]
pub fn tag_scale(
    axis_x: f32,
    tape_only: bool,
    divider: Option<f32>,
    scales: [PriceScale; 2],
) -> PriceScale {
    let [trail, tape] = scales;
    let gutter = if tape_only { tape } else { trail };
    let seam = divider.filter(|divider| !tape_only && *divider < axis_x);
    if seam.is_some() && gutter.inside_tags().is_some() {
        tape
    } else {
        gutter
    }
}

/// The scale [`mark_spans`] gives the stretch covering `rect`: the tape's when
/// `rect` stands on the tape's side of a live seam, otherwise the gutter's.
#[must_use]
pub fn span_scale(
    rect: FlowRect,
    axis_x: f32,
    tape_only: bool,
    divider: Option<f32>,
    scales: [PriceScale; 2],
) -> PriceScale {
    let [trail, tape] = scales;
    let gutter = if tape_only { tape } else { trail };
    let seam = divider.filter(|divider| !tape_only && *divider < axis_x);
    if seam.is_some_and(|seam| rect.left >= seam && rect.right <= axis_x) {
        tape
    } else {
        gutter
    }
}

/// The stretches the price marks are painted in over `canvas`, left to right
/// and edge to edge, so a mark stops at the seam: the trail up to the
/// published `divider`, the tape from it to `axis_x`, and the one gutter past
/// it, on the trail's scale while the trail is shown. One stretch without a
/// tape or with the tape alone. `scales` stand in [`LaneSide`]'s order.
pub fn mark_spans(
    canvas: FlowRect,
    axis_x: f32,
    tape_only: bool,
    divider: Option<f32>,
    scales: [PriceScale; 2],
) -> impl Iterator<Item = MarkSpan> {
    let [trail, tape] = scales;
    let gutter = if tape_only { tape } else { trail };
    let seam = divider.filter(|divider| !tape_only && *divider < axis_x);
    let split = seam.is_some();
    let inside = split && gutter.inside_tags().is_some();
    let tags = if inside { tape } else { gutter };
    let [seam, axis] = seam
        .map_or([canvas.right; 2], |seam| [seam, axis_x])
        .map(|x| x.max(canvas.left).min(canvas.right));
    [
        (canvas.left, seam, gutter, !split),
        (seam, axis, tape, inside),
        (axis, canvas.right, gutter, split && !inside),
    ]
    .into_iter()
    .filter(|(left, right, _, _)| left < right)
    .map(move |(left, right, scale, tags_here)| MarkSpan {
        clip: FlowRect {
            left,
            right,
            ..canvas
        },
        scale,
        tags,
        tags_here,
    })
}

/// The width the candles' price axis fits: tape only fits the candles the
/// beside view it returns to would hold beside a `beside_strip_px` strip, so
/// both views share one price window; otherwise the history pane's own.
#[must_use]
pub fn fit_width(
    tape_only: bool,
    chart_width: f32,
    beside_strip_px: f32,
    history_width: f32,
) -> f32 {
    if tape_only {
        tape_only_candles_px(chart_width, beside_strip_px)
    } else {
        history_width
    }
}

#[cfg(test)]
#[path = "pane_split_tests.rs"]
mod tests;
