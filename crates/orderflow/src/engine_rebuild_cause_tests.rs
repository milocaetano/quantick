//! Every rebuild names its cause at the point the projection decides it.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use super::engine_tests::{bar, confirmation, request, snapshot_event};
use super::*;
use crate::rebuild_cause::{LiveCause, PanRefusal};

fn engine() -> BookEngine {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    engine
}

fn recent(engine: &BookEngine) -> Vec<String> {
    let recent = &engine.rebuilds.recent_settled;
    recent.iter().map(ToString::to_string).collect()
}

#[test]
fn each_settled_rebuild_names_what_moved() {
    let mut engine = engine();
    let bars = [bar(900, 1_100)];
    let mut ask = request(&bars, (98.0, 102.0));

    engine.project(&ask, SettledAge::Due).unwrap();
    ask.price_range = (103.0, 107.0);
    engine.project(&ask, SettledAge::Due).unwrap();
    let mut config = engine.config.clone();
    config.opacity /= 2.0;
    engine.apply_visual_config(config);
    engine.project(&ask, SettledAge::Due).unwrap();
    engine.handle_depth_event(confirmation(11, 1_000));
    engine.project(&ask, SettledAge::Due).unwrap();
    ask.timeline_revision += 1;
    engine.project(&ask, SettledAge::Due).unwrap();

    assert_eq!(
        recent(&engine),
        [
            "invalidated.snapshot",
            "layout.price_rows",
            "invalidated.config.opacity",
            "new_data",
            "timeline",
        ]
    );
    assert_eq!(engine.projection_builds, 5, "one cause per build");
    let counted: u64 = engine.published().rebuilds.settled.values().sum();
    assert_eq!(counted, 5, "the health summary counts the same builds");
}

#[test]
fn a_refused_pan_says_why_and_a_served_one_says_nothing() {
    let mut engine = engine();
    let bars = [bar(900, 1_100), bar(1_100, 1_300), bar(1_300, 1_500)];
    let mut ask = request(&bars, (98.0, 102.0));
    ask.on_newest_bar = false;
    engine.project(&ask, SettledAge::Due).unwrap();

    ask.first_bar_index = 1;
    engine.project(&ask, SettledAge::Pan).unwrap();
    assert!(
        engine.pan_held(),
        "inside the pan interval the last frame answers"
    );
    ask.first_bar_index = 2;
    engine.project(&ask, SettledAge::Recent).unwrap();
    ask.price_range = (103.0, 107.0);
    engine.project(&ask, SettledAge::Pan).unwrap();
    ask.on_newest_bar = true;
    ask.first_bar_index = 0;
    engine.project(&ask, SettledAge::Pan).unwrap();

    let refused = &engine.rebuilds.pan_refused;
    let expected = [
        (PanRefusal::NewestBar, 1),
        (PanRefusal::RowsOrLane, 1),
        (PanRefusal::Interval, 1),
    ];
    assert_eq!(
        refused.iter().map(|(k, v)| (*k, *v)).collect::<Vec<_>>(),
        expected
    );
    assert_eq!(
        recent(&engine)[1..],
        ["layout.first_bar", "layout.price_rows", "layout.first_bar"]
    );
}

#[test]
fn each_live_rebuild_names_what_moved() {
    let mut engine = engine();
    let bars = [bar(900, 1_100)];
    let mut ask = request(&bars, (98.0, 102.0));
    engine.project(&ask, SettledAge::Due).unwrap();
    engine.project(&ask, SettledAge::Due).unwrap();

    ask.lane_now_ms = Some(1_050);
    engine.project(&ask, SettledAge::Due).unwrap();
    engine.handle_depth_event(confirmation(11, 1_000));
    // Inside the worker's cadence: the settled half waits, the live one not.
    engine.project(&ask, SettledAge::Recent).unwrap();
    let mut config = engine.config.clone();
    config.live_lane.window = crate::LaneWindow::Fixed { ms: 7_000 };
    engine.apply_visual_config(config);
    engine.project(&ask, SettledAge::Recent).unwrap();

    let live: Vec<_> = engine
        .rebuilds
        .live
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
    let expected = [
        (LiveCause::SettledRebuilt, 1),
        (LiveCause::TapeWindow, 1),
        (LiveCause::NewData, 1),
        (
            LiveCause::Request(crate::rebuild_cause::RequestPart::LaneNow),
            1,
        ),
    ]
    .map(|(cause, count)| (cause.to_string(), count));
    assert_eq!(live, expected, "an unchanged request rebuilds nothing");
}

#[test]
fn the_duty_cycle_charges_each_rebuild_to_its_stage_on_the_callers_clock() {
    let mut engine = engine();
    let base = std::time::Instant::now();
    let mut ticks = 0_u32;
    // Every reading of the clock is 10 ms later than the one before.
    let mut clock = || {
        ticks += 1;
        base + std::time::Duration::from_millis(10 * u64::from(ticks))
    };
    engine.note_depth_received(base);
    let bars = [bar(900, 1_100)];
    let mut ask = request(&bars, (98.0, 102.0));
    engine
        .project_timed(&ask, SettledAge::Due, &mut clock)
        .unwrap();
    engine.note_depth_projected(clock());
    ask.price_range = (103.0, 107.0);
    engine
        .project_timed(&ask, SettledAge::Due, &mut clock)
        .unwrap();
    engine.note_depth_received(base + std::time::Duration::from_secs(1));
    let duty = engine.published().rebuilds.duty.clone();
    let last = duty.last.expect("a second passed on the clock");
    assert_eq!((last.received, last.projected), (1, 1), "{last:?}");
    assert_eq!(last.settled_us % 10_000, 0, "whole clock steps: {last:?}");
    assert!(last.settled_us > 0 && last.live_us > 0, "{last:?}");
    assert_eq!(last.window_us, 1_000_000, "{last:?}");
}
