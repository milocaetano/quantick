//! Every rebuild names its cause at the point the projection decides it.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use std::time::Duration;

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

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

#[test]
fn each_settled_rebuild_names_what_moved() {
    let mut engine = engine();
    let bars = [bar(900, 1_100)];
    let start = Instant::now();
    let mut ask = request(&bars, (98.0, 102.0));

    engine.project_at(&ask, start).unwrap();
    ask.price_range = (103.0, 107.0);
    engine.project_at(&ask, start + ms(1)).unwrap();
    let mut config = engine.config.clone();
    config.opacity /= 2.0;
    engine.apply_visual_config(config);
    engine.project_at(&ask, start + ms(2)).unwrap();
    engine.handle_depth_event(confirmation(11, 1_000));
    let later = start + PROJECTION_INTERVAL * 2;
    engine.project_at(&ask, later).unwrap();
    ask.timeline_revision += 1;
    engine
        .project_at(&ask, later + PROJECTION_INTERVAL * 2)
        .unwrap();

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
    let start = Instant::now();
    let mut ask = request(&bars, (98.0, 102.0));
    ask.on_newest_bar = false;
    engine.project_at(&ask, start).unwrap();

    ask.first_bar_index = 1;
    engine.project_at(&ask, start + ms(1)).unwrap();
    assert!(
        engine.pan_held(),
        "inside the pan interval the last frame answers"
    );
    ask.first_bar_index = 2;
    engine.project_at(&ask, start + PAN_INTERVAL * 2).unwrap();
    ask.price_range = (103.0, 107.0);
    engine
        .project_at(&ask, start + PAN_INTERVAL * 2 + ms(1))
        .unwrap();
    ask.on_newest_bar = true;
    ask.first_bar_index = 0;
    engine
        .project_at(&ask, start + PAN_INTERVAL * 2 + ms(2))
        .unwrap();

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
    let start = Instant::now();
    let mut ask = request(&bars, (98.0, 102.0));
    engine.project_at(&ask, start).unwrap();
    engine.project_at(&ask, start + ms(1)).unwrap();

    ask.lane_now_ms = Some(1_050);
    engine.project_at(&ask, start + ms(2)).unwrap();
    engine.handle_depth_event(confirmation(11, 1_000));
    engine.project_at(&ask, start + ms(3)).unwrap();
    let mut config = engine.config.clone();
    config.live_lane.window = crate::LaneWindow::Fixed { ms: 7_000 };
    engine.apply_visual_config(config);
    engine.project_at(&ask, start + ms(4)).unwrap();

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
