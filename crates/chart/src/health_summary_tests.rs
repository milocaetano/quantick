use super::fixture::{HIGH_LAG_MS, Owned, SLOW_FRAME_MS};
use super::*;

/// Each threshold fires only past its figure, never at it, and a quiet
/// window breaches nothing.
#[test]
fn each_breach_fires_only_past_its_threshold() {
    type Shape = fn(&mut HealthReading<'_>);
    let rows: [(&str, f32, Shape, Vec<Breach>); 9] = [
        ("quiet", 16.0, |_| {}, vec![]),
        ("frames at the threshold", SLOW_FRAME_MS, |_| {}, vec![]),
        (
            "slow frames",
            25.0,
            |_| {},
            vec![Breach::SlowFrames { frame_avg_ms: 25.0 }],
        ),
        (
            "trade lag at the threshold",
            16.0,
            |r| r.feed_arrival_ms = Some(HIGH_LAG_MS),
            vec![],
        ),
        (
            "trade lag",
            16.0,
            |r| r.feed_arrival_ms = Some(HIGH_LAG_MS + 1),
            vec![Breach::HighTradeLag {
                feed_lag_ms: HIGH_LAG_MS + 1,
            }],
        ),
        (
            "late depth on a book that is off",
            16.0,
            |r| {
                r.book.enabled = false;
                r.book.arrival_latency_ms = Some(HIGH_LAG_MS + 1);
            },
            vec![],
        ),
        (
            "late depth",
            16.0,
            |r| {
                r.book.enabled = true;
                r.book.arrival_latency_ms = Some(HIGH_LAG_MS + 1);
            },
            vec![Breach::HeatmapHighArrival {
                book_arrival_ms: HIGH_LAG_MS + 1,
            }],
        ),
        (
            "cells dropped",
            16.0,
            |r| r.book.dropped_cells = 3,
            vec![Breach::ProjectionCapped {
                dropped_cells: 3,
                dropped_liquidity_events: 0,
            }],
        ),
        (
            "liquidity events dropped",
            16.0,
            |r| r.book.dropped_liquidity_events = 2,
            vec![Breach::ProjectionCapped {
                dropped_cells: 0,
                dropped_liquidity_events: 2,
            }],
        ),
    ];
    for (name, frame_ms, shape, expected) in rows {
        let owned = Owned::framed_at(frame_ms);
        let mut reading = owned.reading();
        shape(&mut reading);
        assert_eq!(reading.breaches(), expected, "row: {name}");
    }
}

/// Folding aggressions is the steady state on a busy tape and loses
/// nothing, so it is never a breach.
#[test]
fn folded_aggressions_are_not_a_breach() {
    let owned = Owned::framed_at(16.0);
    let mut reading = owned.reading();
    reading.book.folded_aggressions = 500;
    assert_eq!(reading.breaches(), vec![]);
}

/// With every threshold crossed, the warnings come in the order the log
/// has always written them.
#[test]
fn breaches_keep_the_warning_order() {
    let owned = Owned::framed_at(40.0);
    let mut reading = owned.reading();
    reading.feed_arrival_ms = Some(HIGH_LAG_MS * 2);
    reading.book.enabled = true;
    reading.book.arrival_latency_ms = Some(HIGH_LAG_MS * 3);
    reading.book.dropped_cells = 1;
    reading.book.dropped_liquidity_events = 1;
    assert_eq!(
        reading.breaches(),
        vec![
            Breach::SlowFrames { frame_avg_ms: 40.0 },
            Breach::HighTradeLag {
                feed_lag_ms: HIGH_LAG_MS * 2
            },
            Breach::HeatmapHighArrival {
                book_arrival_ms: HIGH_LAG_MS * 3
            },
            Breach::ProjectionCapped {
                dropped_cells: 1,
                dropped_liquidity_events: 1,
            },
        ]
    );
}

/// A window that has measured no frame yet reads a zero average, which no
/// threshold calls slow.
#[test]
fn no_frames_yet_is_not_slow() {
    let mut owned = Owned::framed_at(16.0);
    owned.frames = FrameStats::new(120);
    assert_eq!(owned.reading().breaches(), vec![]);
}
