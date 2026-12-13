use super::*;
use crate::progress::{Counts, ProgressClock, WorkerProgress};

/// A clock that never reads the time: the figures here are counts.
struct Still;
impl ProgressClock for Still {
    fn now_ns(&self) -> Option<u64> {
        Some(0)
    }
}

fn snapshot(instance: u64, counts: Counts) -> ProgressSnapshot {
    let mut progress = WorkerProgress::with_clock(std::sync::Arc::new(Still))
        .observer()
        .snapshot();
    progress.instance = Some(instance);
    progress.counts = counts;
    progress
}

fn deferred(instance: u64, deferred: u64) -> ProgressSnapshot {
    snapshot(
        instance,
        Counts {
            deferred,
            ..Counts::default()
        },
    )
}

#[test]
fn the_envelope_edge_is_inside_and_one_print_past_it_is_not() {
    assert_eq!(outside_envelope(0), None);
    assert_eq!(outside_envelope(RETAINED_TRADES_PER_PANE), None);
    assert_eq!(outside_envelope(RETAINED_TRADES_PER_PANE + 1), Some(1));
}

#[test]
fn measured_rates_are_classed_against_the_envelope_at_its_edges() {
    let (sustained, burst, depth) = (
        SUSTAINED_TRADES_PER_S as f64,
        BURST_TRADES_PER_S as f64,
        DEPTH_UPDATES_PER_S as f64,
    );
    assert_eq!(rate_class(0.0, 0.0), "inside");
    assert_eq!(rate_class(sustained, depth), "inside");
    assert_eq!(rate_class(sustained + 1.0, 0.0), "burst");
    assert_eq!(rate_class(burst, depth), "burst");
    assert_eq!(rate_class(burst + 1.0, 0.0), "above");
    assert_eq!(rate_class(0.0, depth + 1.0), "above");
}

#[test]
fn queue_figures_sum_across_workers_and_never_wrap() {
    let mut reading = EnvelopeReading::default();
    let busy = Counts {
        queued: 3,
        parked: 2,
        deferred: 5,
        coalesced_parked: 1,
        ..Counts::default()
    };
    reading.add(&snapshot(1, busy));
    reading.add(&snapshot(2, busy));
    assert_eq!(
        (
            reading.backlog,
            reading.parked,
            reading.deferred,
            reading.coalesced
        ),
        (6, 4, 10, 2)
    );
    assert_eq!(
        reading.pressure_by_worker,
        BTreeMap::from([(1, (5, 0)), (2, (5, 0))])
    );
    reading.add(&deferred(3, u64::MAX));
    assert_eq!(reading.deferred, u64::MAX);
}

/// Every event `warn` emits under a JSON subscriber, as parsed rows.
fn warnings(watch: &mut EnvelopeWatch, reading: &EnvelopeReading) -> Vec<serde_json::Value> {
    #[derive(Clone)]
    struct Sink(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let sink = Sink(std::sync::Arc::default());
    let writer = sink.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || watch.warn(reading));
    let bytes = sink.0.lock().unwrap().clone();
    String::from_utf8(bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn codes(rows: &[serde_json::Value]) -> Vec<&str> {
    rows.iter()
        .map(|row| row["fields"]["event_code"].as_str().unwrap())
        .collect()
}

fn reading_of(workers: &[ProgressSnapshot]) -> EnvelopeReading {
    let mut reading = EnvelopeReading::default();
    for worker in workers {
        reading.add(worker);
    }
    reading
}

#[test]
fn a_new_overflow_warns_once_and_an_old_one_stays_quiet() {
    let mut watch = EnvelopeWatch::default();
    assert!(warnings(&mut watch, &EnvelopeReading::default()).is_empty());
    let overflowed = reading_of(&[deferred(1, 40)]);
    let rows = warnings(&mut watch, &overflowed);
    assert_eq!(codes(&rows), ["LIVE_QUEUE_DEFERRED"]);
    assert_eq!(rows[0]["fields"]["deferred_since_summary"], 40);
    assert_eq!(rows[0]["level"], "WARN");
    // The cumulative count has not moved: nothing new to say.
    assert!(warnings(&mut watch, &overflowed).is_empty());
}

#[test]
fn a_worker_waiting_on_a_ui_behind_on_its_reads_warns_too() {
    let mut watch = EnvelopeWatch::default();
    let waited = reading_of(&[snapshot(
        4,
        Counts {
            output_blocked: 12,
            ..Counts::default()
        },
    )]);
    let rows = warnings(&mut watch, &waited);
    assert_eq!(codes(&rows), ["LIVE_QUEUE_DEFERRED"]);
    assert_eq!(rows[0]["fields"]["output_blocked_since_summary"], 12);
    assert_eq!(rows[0]["fields"]["deferred_since_summary"], 0);
    assert!(warnings(&mut watch, &waited).is_empty());
}

#[test]
fn an_overflow_after_a_busier_pane_closed_still_warns() {
    let mut watch = EnvelopeWatch::default();
    warnings(
        &mut watch,
        &reading_of(&[deferred(1, 5_000), deferred(2, 0)]),
    );
    // Worker 1 is gone with its 5,000; worker 2 overflowed 3,000 times.
    // The window-wide total fell, and the news must still be told.
    let rows = warnings(&mut watch, &reading_of(&[deferred(2, 3_000)]));
    assert_eq!(codes(&rows), ["LIVE_QUEUE_DEFERRED"]);
    assert_eq!(rows[0]["fields"]["deferred_since_summary"], 3_000);
}

#[test]
fn a_pane_past_the_envelope_warns_once_per_crossing() {
    let mut watch = EnvelopeWatch::default();
    let edge = EnvelopeReading {
        retained_trades: RETAINED_TRADES_PER_PANE,
        retained_owner: Some((3, 9)),
        ..EnvelopeReading::default()
    };
    assert!(warnings(&mut watch, &edge).is_empty());
    let past = EnvelopeReading {
        retained_trades: RETAINED_TRADES_PER_PANE + 25,
        ..edge.clone()
    };
    let rows = warnings(&mut watch, &past);
    assert_eq!(codes(&rows), ["LIVE_ENVELOPE_EXCEEDED"]);
    let fields = &rows[0]["fields"];
    assert_eq!(
        (fields["tab"].as_u64(), fields["pane"].as_u64()),
        (Some(3), Some(9))
    );
    assert_eq!(fields["excess_trades"], 25);
    // Still past it on the next summary: already said.
    assert!(warnings(&mut watch, &past).is_empty());
    // Another pane becomes the one past it: that is news.
    let other = EnvelopeReading {
        retained_owner: Some((3, 10)),
        ..past.clone()
    };
    assert_eq!(
        codes(&warnings(&mut watch, &other)),
        ["LIVE_ENVELOPE_EXCEEDED"]
    );
    // Back inside, then past again: a second crossing.
    assert!(warnings(&mut watch, &edge).is_empty());
    assert_eq!(
        codes(&warnings(&mut watch, &past)),
        ["LIVE_ENVELOPE_EXCEEDED"]
    );
}
