//! The pane split's decisions: one table over the lane's views and the live
//! strip's width, the side a point stands on, and the candles' fit width in
//! either view.

use super::{fit_width, mark_spans, resolve, side_at, span_scale, tag_scale};
use crate::flow_band::TRAIL_CANDLES_MIN_PX;
use crate::flow_geometry::FlowRect;
use crate::geometry::PriceScale;
use crate::price_axis_fit::tape_only_candles_px;
use quantick_orderflow::{LaneSide, LaneView, LiveLaneStyle};

const CHART: FlowRect = FlowRect {
    left: 20.0,
    top: 30.0,
    right: 1020.0,
    bottom: 630.0,
};
const STRIP_TOP: f32 = 610.0;
const STRIP_PX: f32 = 40.0;

/// The shipped lane with `edit` applied.
fn lane(edit: impl FnOnce(&mut LiveLaneStyle)) -> Option<LiveLaneStyle> {
    let mut lane = LiveLaneStyle::default();
    edit(&mut lane);
    Some(lane)
}

/// Every row: the divider, the candles' right edge and the strip's left edge
/// it expects. The strip always runs from the chart's top to the time strip
/// and ends at the divider; the history pane always ends at the candles.
#[test]
fn the_split_follows_the_lane_view_and_the_strip() {
    let beside = LiveLaneStyle::default().resolved_width_px(CHART.width());
    let divider = CHART.right - beside;
    let floor = CHART.left + TRAIL_CANDLES_MIN_PX;
    let rows = [
        ("no lane", None, STRIP_PX, None, None, None),
        (
            "beside, no strip",
            lane(|_| {}),
            0.0,
            Some(divider),
            Some(divider),
            None,
        ),
        (
            // The trail's override lands after the clearance: the candles stop
            // at the strip, not at the divider.
            "beside, the strip carved off the candles",
            lane(|_| {}),
            STRIP_PX,
            Some(divider),
            Some(divider - STRIP_PX),
            Some(divider - STRIP_PX),
        ),
        (
            "a strip too wide keeps the candles' floor",
            lane(|_| {}),
            5_000.0,
            Some(divider),
            Some(floor),
            Some(floor),
        ),
        (
            "tape off: no divider, the candles take the whole chart",
            lane(|lane| {
                lane.set_enabled(false);
            }),
            STRIP_PX,
            None,
            None,
            None,
        ),
        (
            "tape only: the divider on the chart's left, no strip",
            lane(|lane| {
                lane.set_tape_only(true);
            }),
            STRIP_PX,
            Some(CHART.left),
            Some(CHART.left),
            None,
        ),
        (
            // The divider shows the close the drag previews; the plot keeps the
            // committed beside view, so the strip stays on the trail.
            "a drag-close carves the committed view",
            lane(|lane| lane.drag_close = Some(LaneView::CandlesOnly)),
            STRIP_PX,
            Some(CHART.right),
            Some(CHART.right - STRIP_PX),
            Some(CHART.right - STRIP_PX),
        ),
    ];
    for (row, lane, strip_px, divider, candles_right, strip_left) in rows {
        let split = resolve(CHART, STRIP_TOP, lane.as_ref(), strip_px);
        assert_eq!(split.lane_divider_x, divider, "{row}: divider");
        assert_eq!(split.candles_right, candles_right, "{row}: candles");
        let strip = strip_left.zip(divider).map(|(left, right)| FlowRect {
            left,
            top: CHART.top,
            right,
            bottom: STRIP_TOP,
        });
        assert_eq!(split.live_strip, strip, "{row}: strip");
        let history = CHART.with_right(candles_right.unwrap_or(CHART.right));
        assert_eq!(split.history, history, "{row}: history");
    }
}

#[test]
fn a_point_stands_on_one_side_of_the_divider() {
    const DIVIDER: Option<f32> = Some(700.0);
    let (trail, tape) = (Some(LaneSide::Trail), Some(LaneSide::Tape));
    for (row, tape_only, divider, at, side) in [
        (
            "the trail's last pixel",
            false,
            DIVIDER,
            [699.9, 300.0],
            trail,
        ),
        ("on the divider", false, DIVIDER, [700.0, 300.0], tape),
        ("past the divider", false, DIVIDER, [880.0, 300.0], tape),
        ("no tape", false, None, [880.0, 300.0], trail),
        ("tape only", true, None, [30.0, 300.0], tape),
        (
            "the chart's first corner",
            false,
            DIVIDER,
            [20.0, 30.0],
            trail,
        ),
        (
            "the chart's last corner",
            false,
            DIVIDER,
            [1020.0, 630.0],
            tape,
        ),
        ("left of the chart", false, DIVIDER, [19.0, 300.0], None),
        ("right of the chart", false, DIVIDER, [1021.0, 300.0], None),
        ("above the chart", true, None, [300.0, 29.0], None),
        ("below the chart", true, None, [300.0, 631.0], None),
    ] {
        assert_eq!(side_at(CHART, tape_only, divider, at), side, "{row}");
    }
}

/// On two scales that never agree, a price stands on the row of the side each
/// pixel belongs to, the seam included, and on the shown trail's in the gutter;
/// the stretches cover the canvas once.
#[test]
fn a_price_mark_stands_on_the_scale_of_the_side_it_crosses() {
    const AXIS_X: f32 = 1020.0;
    let canvas = CHART.with_right(1090.0);
    let trail = PriceScale::from_range(90.0, 110.0, CHART.top, CHART.bottom);
    let tape = PriceScale::from_range(99.0, 103.0, CHART.top, CHART.bottom);
    assert_ne!(trail.y(101.0), tape.y(101.0));
    for (row, tape_only, divider, edges) in [
        ("both", false, Some(700.0), vec![700.0, AXIS_X]),
        ("the trail alone", false, None, vec![]),
        ("the tape alone", true, None, vec![]),
        (
            "the tape alone, a divider left over",
            true,
            Some(700.0),
            vec![],
        ),
        (
            "the trail closed to the edge",
            false,
            Some(20.0),
            vec![AXIS_X],
        ),
        ("the divider held at the axis", false, Some(AXIS_X), vec![]),
    ] {
        let spans: Vec<_> = mark_spans(canvas, AXIS_X, tape_only, divider, [trail, tape]).collect();
        let mut left = canvas.left;
        for (span, right) in spans.iter().zip(edges.iter().chain([&canvas.right])) {
            assert_eq!((span.clip.left, span.clip.right), (left, *right), "{row}");
            assert_eq!((span.clip.top, span.clip.bottom), (30.0, 630.0), "{row}");
            left = *right;
        }
        assert_eq!(spans.len(), edges.len() + 1, "{row}");
        let at = |x: f32| {
            let mut under = spans
                .iter()
                .filter(|s| s.clip.left <= x && x < s.clip.right);
            let span = under.next().expect("covered");
            assert_eq!(under.next(), None, "{row}: {x} painted twice");
            span.scale.y(101.0)
        };
        for x in [20.0, 699.9, 700.0, 1019.9] {
            let own = match side_at(CHART, tape_only, divider, [x, 300.0]).unwrap() {
                LaneSide::Trail => trail,
                LaneSide::Tape => tape,
            };
            assert_eq!(at(x), own.y(101.0), "{row}: {x}");
        }
        let gutter = if tape_only { tape } else { trail };
        assert_eq!(at(1050.0), gutter.y(101.0), "{row}: the gutter");
    }
}

/// The price tags stand on the gutter's scale, or beside a closed axis on the
/// scale of the side they stand in: the tape while it is shown. Exactly one
/// stretch carries the tags, on that same scale.
#[test]
fn the_price_tags_stand_on_the_side_under_them() {
    let canvas = CHART.with_right(1090.0);
    let trail = PriceScale::from_range(90.0, 110.0, CHART.top, CHART.bottom);
    let tape = PriceScale::from_range(99.0, 103.0, CHART.top, CHART.bottom);
    for (closed, tape_only, divider, side) in [
        (false, false, Some(700.0), LaneSide::Trail),
        (true, false, Some(700.0), LaneSide::Tape),
        (true, false, None, LaneSide::Trail),
        (false, true, None, LaneSide::Tape),
        (true, true, None, LaneSide::Tape),
        (true, false, Some(1020.0), LaneSide::Trail),
    ] {
        let room = if closed { -60.0 } else { 60.0 };
        let scales = [trail, tape].map(|scale| scale.with_tag_room(room));
        let own = scales[side as usize];
        assert_eq!(
            tag_scale(1020.0, tape_only, divider, scales),
            own,
            "tag_scale closed {closed}, {divider:?}: {side:?}"
        );
        let spans: Vec<_> = mark_spans(canvas, 1020.0, tape_only, divider, scales).collect();
        for span in &spans {
            assert_eq!(span.tags, own, "closed {closed}, {divider:?}: {side:?}");
        }
        let carriers: Vec<_> = spans.iter().filter(|span| span.tags_here).collect();
        assert_eq!(
            carriers.len(),
            1,
            "one tag-carrying stretch: closed {closed}, {divider:?}"
        );
        assert_eq!(
            carriers[0].scale, own,
            "carrier scale matches tags: closed {closed}, {divider:?}"
        );
    }
}

/// The live book strip always stands on the same side and scale that
/// `mark_spans` gives its rect, never straddling a seam.
#[test]
fn the_live_strip_stands_on_the_scale_mark_spans_gives_it() {
    const AXIS_X: f32 = 1020.0;
    let canvas = CHART.with_right(1090.0);
    let trail = PriceScale::from_range(90.0, 110.0, CHART.top, CHART.bottom);
    let tape = PriceScale::from_range(99.0, 103.0, CHART.top, CHART.bottom);
    let scales = [trail, tape];
    for (row, lane) in [
        ("beside", lane(|_| {})),
        (
            "drag-close toward candles",
            lane(|lane| lane.drag_close = Some(LaneView::CandlesOnly)),
        ),
        ("tape off (gutter strip)", None),
    ] {
        let split = resolve(CHART, STRIP_TOP, lane.as_ref(), STRIP_PX);
        let strip = split.live_strip.unwrap_or(FlowRect {
            left: AXIS_X - STRIP_PX,
            top: CHART.top,
            right: AXIS_X,
            bottom: STRIP_TOP,
        });
        let spans: Vec<_> =
            mark_spans(canvas, AXIS_X, false, split.lane_divider_x, scales).collect();
        let covering: Vec<_> = spans
            .iter()
            .filter(|s| s.clip.left < strip.right && strip.left < s.clip.right)
            .collect();
        assert_eq!(covering.len(), 1, "{row}: strip must not straddle a seam");
        let chosen = span_scale(strip, AXIS_X, false, split.lane_divider_x, scales);
        assert_eq!(chosen, covering[0].scale, "{row}: strip scale matches span");
        assert_eq!(chosen, trail, "{row}: live strip belongs to the trail");
    }
}

/// Tape only fits the candles the beside view it returns to would hold, so
/// both views share one price window; beside, the history pane's own width.
#[test]
fn tape_only_fits_the_candles_of_the_view_it_returns_to() {
    let history_width = 123.0;
    let fit = |tape_only| fit_width(tape_only, CHART.width(), STRIP_PX, history_width);
    assert_eq!(fit(false), history_width);
    assert_eq!(fit(true), tape_only_candles_px(CHART.width(), STRIP_PX));
}
