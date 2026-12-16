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

/// A clock that never reads the time: the envelope figures are counts.
struct Still;
impl quantick_backpressure::progress::ProgressClock for Still {
    fn now_ns(&self) -> Option<u64> {
        Some(0)
    }
}

fn worker(instance: u64, queued: u64, parked: u64) -> (&'static str, ProgressSnapshot) {
    use quantick_backpressure::progress::{Counts, WorkerProgress};
    let mut progress = WorkerProgress::with_clock(std::sync::Arc::new(Still))
        .observer()
        .snapshot();
    progress.instance = Some(instance);
    progress.counts = Counts {
        queued,
        parked,
        ..Counts::default()
    };
    ("indicator", progress)
}

fn pane(
    pane: u64,
    workers: Vec<(&'static str, ProgressSnapshot)>,
    retained_trades: usize,
) -> EnvelopePane<Vec<(&'static str, ProgressSnapshot)>> {
    EnvelopePane {
        tab: 1,
        pane,
        workers,
        retained_trades,
        retained_bars: retained_trades / 10,
    }
}

/// Queue figures sum over every pane's workers; the retained tape is the
/// pane holding the most, the first one on a tie; the rate class is
/// `rate_class`'s.
#[test]
fn the_live_envelope_sums_workers_and_keeps_the_largest_tape() {
    let tied = LiveEnvelope::observe(
        0.0,
        0.0,
        [
            pane(1, vec![worker(1, 2, 1), worker(2, 3, 0)], 500),
            pane(2, vec![worker(3, 5, 4)], 500),
        ],
    );
    assert_eq!((tied.backlog, tied.parked), (10, 5), "every worker counted");
    assert_eq!(
        tied.retained_owner,
        Some((1, 1)),
        "a tie keeps the first pane"
    );
    assert_eq!((tied.retained_trades, tied.retained_bars), (500, 50));
    assert_eq!(tied.live_rate, rate_class(0.0, 0.0));

    let larger = LiveEnvelope::observe(2_500.0, 10.0, [pane(1, vec![], 500), pane(2, vec![], 501)]);
    assert_eq!(
        larger.retained_owner,
        Some((1, 2)),
        "strictly more takes it"
    );
    assert_eq!((larger.retained_trades, larger.retained_bars), (501, 50));
    assert_eq!(larger.live_rate, rate_class(2_500.0, 10.0));
    assert_eq!(larger.live_rate, "above");
}
