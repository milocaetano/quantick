use super::same_but_axis;
use crate::DotZoom;
use crate::engine::ProjectionRequest;
use crate::engine::engine_tests::{bar, request};

fn zoom() -> DotZoom {
    DotZoom {
        native_tape: true,
        tape_window_ms: 60_000,
        tape_level_ticks: 1,
        candle_level_ticks: 1,
        lane_bars: Vec::new(),
        tape_lead_share: 0.0,
    }
}

type Change = fn(&mut ProjectionRequest);

/// Each row changes one field besides the axis; only the axis alone may
/// keep the live half, whatever the field's place in the request.
#[test]
fn only_the_axis_may_differ_between_requests_that_share_a_live_half() {
    let old = request(&[], (98.0, 102.0));
    let rows: [(&str, Change, bool); 12] = [
        ("nothing", |_| {}, true),
        ("the axis", |ask| ask.price_range.1 += 1.0, true),
        ("the timeline", |ask| ask.timeline_revision += 1, false),
        ("the first bar", |ask| ask.first_bar_index = 3, false),
        (
            "the closed bars",
            |ask| ask.closed.push(bar(0, 60_000)),
            false,
        ),
        (
            "the partial bar",
            |ask| ask.partial = Some(bar(0, 60_000)),
            false,
        ),
        ("the lane", |ask| ask.lane = false, false),
        ("the newest bar", |ask| ask.on_newest_bar = false, false),
        (
            "the lane reference",
            |ask| ask.lane_reference_ms = Some(5),
            false,
        ),
        ("the clock", |ask| ask.lane_now_ms = Some(5), false),
        ("the end cap", |ask| ask.lane_end_cap_ms = Some(5), false),
        ("the dot zoom", |ask| ask.dot_zoom = Some(zoom()), false),
    ];
    for (row, change, expected) in rows {
        for axis_too in [false, true] {
            let mut new = old.clone();
            change(&mut new);
            if axis_too {
                new.price_range.0 -= 1.0;
            }
            assert_eq!(
                same_but_axis(&old, &new),
                expected,
                "{row}, axis moved: {axis_too}"
            );
        }
    }
}
