//! The pane split's decisions: one table over the lane's views and the live
//! strip's width, and the candles' fit width in either view.

use super::{fit_width, resolve};
use crate::flow_band::TRAIL_CANDLES_MIN_PX;
use crate::flow_geometry::FlowRect;
use crate::price_axis_fit::tape_only_candles_px;
use quantick_orderflow::{LANE_FOLD_RAIL_PX, LaneView, LiveLaneStyle};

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
    let rail = CHART.right - LANE_FOLD_RAIL_PX;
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
            "tape off: no divider, only the rail kept clear",
            lane(|lane| {
                lane.set_enabled(false);
            }),
            STRIP_PX,
            None,
            Some(rail),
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
            Some(rail),
            Some(rail - STRIP_PX),
            Some(rail - STRIP_PX),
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

/// Tape only fits the candles the beside view it returns to would hold, so
/// both views share one price window; beside, the history pane's own width.
#[test]
fn tape_only_fits_the_candles_of_the_view_it_returns_to() {
    let history_width = 123.0;
    let fit = |tape_only| fit_width(tape_only, CHART.width(), STRIP_PX, history_width);
    assert_eq!(fit(false), history_width);
    assert_eq!(fit(true), tape_only_candles_px(CHART.width(), STRIP_PX));
}
