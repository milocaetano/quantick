//! The pane's split, resolved in one place: where the tape's divider stands,
//! where the candles stop, the live strip's column on the trail, the history
//! pane left of them, and each side's own rectangle and price gutter
//! ([`PaneSides`]).
//!
//! The candles' right edge has three writers, the lane's clearance, the
//! trail's gutter and its strip; [`resolve`] applies them in that order, so no
//! caller has to.

use quantick_orderflow::{LaneSide, LaneView, LiveLaneStyle};

use crate::flow_band::trail_strip;
use crate::flow_geometry::{FlowRect, ProjectedLayout, lane_divider_x};
use crate::geometry::PriceScale;
use crate::price_axis_fit::tape_only_candles_px;
use crate::price_tag::is_closed;

/// Split the bottom time strip at the lane's divider: the candles' own time
/// axis on the left, the lane's on the right.
#[must_use]
pub fn split_time_strip(strip: FlowRect, divider_x: Option<f32>) -> (FlowRect, Option<FlowRect>) {
    let Some(divider) = divider_x.filter(|x| *x >= strip.left && *x <= strip.right) else {
        return (strip, None);
    };
    (
        strip.with_right(divider),
        Some(FlowRect {
            left: divider,
            ..strip
        }),
    )
}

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

/// Each side's own rectangle over one frame's chart. With both sides shown the
/// trail keeps its height, over its indicator panes, and has its own price
/// gutter left of the divider; the tape reaches the time strip and reads the
/// pane's outer gutter.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PaneSides {
    pub tape_only: bool,
    /// [`divider`], where the tape starts.
    pub divider: Option<f32>,
    /// The trail's gutter, as wide as the outer one.
    pub gutter_px: f32,
    /// The time strip's top, where the tape ends.
    pub tape_bottom: f32,
}

impl PaneSides {
    /// The divider, while a side stands either side of it.
    #[must_use]
    pub fn seam(self, chart: FlowRect) -> Option<f32> {
        (self.divider).filter(|at| !self.tape_only && *at > chart.left && *at < chart.right)
    }

    /// The trail's price gutter, between its chart and the tape.
    #[must_use]
    pub fn inner_gutter(self, chart: FlowRect) -> Option<FlowRect> {
        let seam = self.seam(chart).filter(|_| self.gutter_px > 0.0)?;
        Some(FlowRect {
            left: (seam - self.gutter_px).max(chart.left),
            right: seam,
            ..chart
        })
    }

    /// The trail's price column as the hand takes it: while the `outer` one is
    /// closed, as far into its chart as that one reaches from `grab_left`, and
    /// never past the pane.
    #[must_use]
    pub fn trail_band(self, chart: FlowRect, outer: FlowRect, grab_left: f32) -> Option<FlowRect> {
        let inner = self.inner_gutter(chart)?;
        let reach = f32::from(is_closed(outer)) * (outer.left - grab_left);
        Some(FlowRect {
            left: (inner.left - reach).max(chart.left),
            ..inner
        })
    }

    /// `side`'s chart: the one its price scale, its marks and its orders
    /// stand on. The whole `chart` while the other side is off screen.
    #[must_use]
    pub fn rect(self, chart: FlowRect, side: LaneSide) -> FlowRect {
        let Some(seam) = self.seam(chart) else {
            return chart;
        };
        match side {
            LaneSide::Trail => chart.with_right(self.inner_gutter(chart).map_or(seam, |g| g.left)),
            LaneSide::Tape => FlowRect {
                left: seam,
                ..self.plot(chart)
            },
        }
    }

    /// `chart` down to the tape's foot, where the pane reads the pointer.
    #[must_use]
    pub fn plot(self, chart: FlowRect) -> FlowRect {
        FlowRect {
            bottom: chart.bottom.max(self.tape_bottom),
            ..chart
        }
    }

    /// Where a hand on `side` may act: that side's heights, across the whole
    /// chart, so a drag that crosses the divider keeps its own price scale.
    #[must_use]
    pub fn reach(self, chart: FlowRect, side: LaneSide) -> FlowRect {
        FlowRect {
            left: chart.left,
            right: chart.right,
            ..self.rect(chart, side)
        }
    }

    /// The tape's width in pixels: from [`Self::seam`] when split, else from `history_right`.
    #[must_use]
    pub fn lane_width_px(self, chart: FlowRect, history_right: f32, trail_strip_px: f32) -> f32 {
        self.seam(chart).map_or_else(
            || (chart.right - history_right - trail_strip_px).max(0.0),
            |seam| (chart.right - seam).max(0.0),
        )
    }

    /// `layout` with each side's own rectangle.
    #[must_use]
    pub fn lay<'a>(self, mut layout: ProjectedLayout<'a>) -> ProjectedLayout<'a> {
        let chart = layout.chart_rect;
        layout.inner_gutter_px = self.inner_gutter(chart).map_or(0.0, FlowRect::width);
        if self.seam(chart).is_some() {
            layout.tape_bottom = self.plot(chart).bottom;
        }
        layout
    }

    /// The side `at` stands on: the one rule for whose price axis a pointer
    /// reads. `None` off both charts and on the trail's gutter, which is
    /// neither's. The tape starts on the published divider itself, and
    /// `tape_only` is the tape everywhere.
    #[must_use]
    pub fn side_at(self, chart: FlowRect, [x, y]: [f32; 2]) -> Option<LaneSide> {
        let plot = self.plot(chart);
        let inside = plot.left <= x && x <= plot.right && plot.top <= y && y <= plot.bottom;
        if !inside {
            None
        } else if self.tape_only || self.divider.is_some_and(|at| x >= at) {
            Some(LaneSide::Tape)
        } else {
            let gutter = self.inner_gutter(chart).is_some_and(|g| x >= g.left);
            (!gutter && y <= chart.bottom).then_some(LaneSide::Trail)
        }
    }

    /// The gutter `side`'s prices are written in, `outer` being the pane's.
    #[must_use]
    pub fn gutter(self, chart: FlowRect, outer: FlowRect, side: LaneSide) -> FlowRect {
        (self.inner_gutter(chart))
            .filter(|_| side == LaneSide::Trail)
            .unwrap_or(outer)
    }

    /// The scales under the drawings' level tags and a closed axis's strip
    /// numbers: each side's own beside the trail's gutter, else [`tag_scale`].
    #[must_use]
    pub fn tag_scales(
        self,
        chart: FlowRect,
        axis_x: f32,
        scales: [PriceScale; 2],
    ) -> [PriceScale; 2] {
        if self.inner_gutter(chart).is_some() {
            scales
        } else {
            [tag_scale(axis_x, self.tape_only, self.divider, scales); 2]
        }
    }
}

/// The split of `chart` for a pane with `lane`, or none, and a live strip
/// `live_strip_px` wide reaching down to `strip_top`. `gutter_px` is the
/// trail's own price gutter beside the tape ([`PaneSides::inner_gutter`]).
///
/// The candles first keep clear of the lane and that gutter; beside them the
/// trail's strip then stops the candles at its left edge.
#[must_use]
pub fn resolve(
    chart: FlowRect,
    strip_top: f32,
    lane: Option<&LiveLaneStyle>,
    (live_strip_px, gutter_px): (f32, f32),
) -> PaneSplit {
    let divider = divider(chart, lane);
    let sides = PaneSides {
        tape_only: false,
        divider,
        gutter_px,
        tape_bottom: strip_top,
    };
    let edge = sides
        .inner_gutter(chart)
        .map(|gutter| gutter.left)
        .or(divider);
    let mut candles_right = edge;
    let trail = trail_strip(lane.map(plot_lane_view), chart.left, edge, live_strip_px);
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

/// One stretch of the pane and the price scale every mark in it stands on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkSpan {
    pub clip: FlowRect,
    pub scale: PriceScale,
    /// The scale under the price tags: the gutter's, or beside a closed axis
    /// the one of the side they stand in.
    pub tags: PriceScale,
    /// Whether this stretch holds the price tags (the gutter while open, the
    /// tape while closed beside a seam, the trail beside its own gutter, or
    /// the sole stretch without a seam).
    pub tags_here: bool,
    /// The side whose chart and gutter this stretch's marks stand on.
    pub side: LaneSide,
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
/// published divider, the tape from it on. With the trail's own gutter each
/// stretch ends in its side's gutter. Without it the one gutter past `axis_x`
/// is a third stretch, on the trail's scale while the trail is shown. One
/// stretch without a tape or with the tape alone. `scales` stand in
/// [`LaneSide`]'s order.
pub fn mark_spans(
    canvas: FlowRect,
    axis_x: f32,
    sides: PaneSides,
    chart: FlowRect,
    scales: [PriceScale; 2],
) -> impl Iterator<Item = MarkSpan> {
    let [trail, tape] = scales;
    let PaneSides {
        tape_only, divider, ..
    } = sides;
    let only = if tape_only {
        LaneSide::Tape
    } else {
        LaneSide::Trail
    };
    let gutter = scales[only as usize];
    let seam = divider.filter(|divider| !tape_only && *divider < axis_x);
    let split = seam.is_some();
    let own_gutter = sides.inner_gutter(chart).is_some();
    let inside = split && gutter.inside_tags().is_some();
    let tags = if inside { tape } else { gutter };
    let [seam, axis] = seam
        .map_or([canvas.right; 2], |seam| {
            [seam, if own_gutter { canvas.right } else { axis_x }]
        })
        .map(|x| x.max(canvas.left).min(canvas.right));
    [
        (canvas.left, seam, only, !split || own_gutter),
        (seam, axis, LaneSide::Tape, inside && !own_gutter),
        (axis, canvas.right, only, split && !inside),
    ]
    .into_iter()
    .filter(|(left, right, _, _)| left < right)
    .map(move |(left, right, side, tags_here)| {
        let scale = if side == LaneSide::Tape { tape } else { trail };
        MarkSpan {
            clip: FlowRect {
                left,
                right,
                ..canvas
            },
            scale,
            tags: if own_gutter { scale } else { tags },
            tags_here,
            side,
        }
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
