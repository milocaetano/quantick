use quantick_plugin_protocol::{Decimal, PluginTradeSide};

use super::*;

fn trade(agg_id: u64, timestamp_ms: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms,
        price: Decimal::ONE,
        quantity: Decimal::ONE,
        side: PluginTradeSide::Buy,
    }
}

fn gap(from_ms: i64, to_ms: i64, missing: u64) -> Option<Gap> {
    Some(Gap {
        from_ms,
        to_ms,
        missing,
        non_monotonic: false,
    })
}

#[test]
fn a_hole_is_labelled_once_and_the_first_print_invents_none() {
    let mut tracker = Continuity::default();
    assert_eq!(tracker.observe(&trade(10, 100)), None);
    assert_eq!(tracker.observe(&trade(14, 100)), gap(100, 100, 3));
    assert_eq!(tracker.observe(&trade(15, 100)), None);
}

#[test]
fn a_late_reorder_cannot_move_the_next_gap_backwards() {
    let mut tracker = Continuity::default();
    tracker.observe(&trade(100, 1_000));
    let late = tracker.observe(&trade(90, 500)).expect("out of order");
    assert!(late.non_monotonic);
    assert_eq!(late.missing, 0);
    assert_eq!(tracker.observe(&trade(102, 1_020)), gap(1_000, 1_020, 1));
}

/// A log excerpt alone has to say what happened to the sequence.
#[test]
fn every_anomaly_is_logged_with_its_fields() {
    use std::sync::{Arc, Mutex};
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || Sink(sink.clone()))
        .with_ansi(false)
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let mut tracker = Continuity::default();
        for (id, at) in [(1, 100), (5, 120), (5, 120), (3, 90)] {
            tracker.observe(&trade(id, at));
        }
    });
    let log = String::from_utf8(lines.lock().unwrap().clone()).unwrap();
    for wanted in [
        "aggTrade gap",
        "expected_agg_id=2",
        "got_agg_id=5",
        "missing=3",
        "aggTrade duplicate",
        "aggTrade out of order",
        "last_ms=120",
        "got_ms=90",
    ] {
        assert!(log.contains(wanted), "{wanted} missing: {log}");
    }
}
