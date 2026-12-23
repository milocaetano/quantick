#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use rust_decimal::Decimal;

use super::LiquidityHistory;
use super::fixtures::btc_depth_updates;
use crate::capture::CaptureConfig;

fn config() -> CaptureConfig {
    CaptureConfig {
        price_grouping: Decimal::ONE,
        ..CaptureConfig::default()
    }
}

fn replayed(config: CaptureConfig, updates: usize) -> LiquidityHistory {
    let (snapshot, updates) = btc_depth_updates(updates);
    let mut history = LiquidityHistory::new(config);
    history.install_snapshot(1_000, 1, snapshot).unwrap();
    for (at_ms, delta) in &updates {
        history.apply_delta(*at_ms, delta).unwrap();
    }
    history
}

#[test]
fn the_same_updates_give_the_same_records() {
    let (a, b) = (replayed(config(), 600), replayed(config(), 600));
    let records = |history: &LiquidityHistory| history.exact_runs().collect::<Vec<_>>();
    assert!(!records(&a).is_empty());
    assert_eq!(records(&a), records(&b));
}

#[test]
fn the_byte_cap_bounds_the_exact_log() {
    let capped = CaptureConfig {
        max_history_bytes: 256 * 1_024,
        ..config()
    };
    let history = replayed(capped.clone(), 6_000);
    let (_, exact_share) = capped.history_byte_split();
    assert!(history.exact_log_bytes() <= exact_share);
    assert!(
        history.exact_log_bytes() > exact_share / 4,
        "evicted no further than one block past the cap"
    );
    assert!(
        history.approximate_history_bytes() <= capped.max_history_bytes,
        "the exact log and the display side share one cap"
    );
    assert!(history.exact_evicted_through_ms().is_some());
}

/// Release bench over the full-depth fixture: ingest time per update and
/// the bytes the history holds per 10,000 updates.
///
/// ```sh
/// cargo test --release -p quantick-orderflow-core exact_log_bench -- --ignored --nocapture
/// ```
#[test]
#[ignore = "bench: run in release with --ignored --nocapture"]
fn exact_log_bench() {
    const UPDATES: usize = 10_000;
    const ROUNDS: usize = 9;
    let (snapshot, updates) = btc_depth_updates(UPDATES);
    let mut laps: Vec<Duration> = Vec::new();
    let mut last = None;
    for _ in 0..ROUNDS {
        let mut history = LiquidityHistory::new(config());
        history
            .install_snapshot(1_000, 1, snapshot.clone())
            .unwrap();
        let started = Instant::now();
        for (at_ms, delta) in &updates {
            history.apply_delta(*at_ms, delta).unwrap();
        }
        laps.push(started.elapsed());
        last = Some(history);
    }
    laps.sort();
    let history = last.unwrap();
    let median_ns = laps[ROUNDS / 2].as_nanos() as f64 / UPDATES as f64;
    println!(
        "ingest: {median_ns:.0} ns per update (median of {ROUNDS}); display runs {} archived; \
         history {} bytes per 10k updates, both sides; exact log {} records, {} bytes per 10k \
         updates",
        history.archived_run_count(),
        history.approximate_history_bytes(),
        history.exact_runs().count(),
        history.exact_log_bytes(),
    );
    let capped = CaptureConfig {
        max_history_bytes: 1_024 * 1_024,
        ..config()
    };
    let history = replayed(capped, UPDATES);
    println!(
        "byte cap 1 MiB: exact log {} records, {} bytes, evicted through {:?}",
        history.exact_runs().count(),
        history.exact_log_bytes(),
        history.exact_evicted_through_ms(),
    );
}
