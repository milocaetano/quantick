//! How long the default caps keep the busiest crypto book measured: two
//! hours and a margin, on the chart and in the exact log.
use super::LiquidityHistory;
use super::fixtures::{BUSY_CHANGES_PER_S, BUSY_RUNS_PER_S, BusyBook};
use crate::capture::{CaptureConfig, DEFAULT_RETENTION_MS};
use rust_decimal::Decimal;

const TWO_HOURS_S: usize = 2 * 60 * 60;

/// `seconds` of the busy book under the default caps.
fn recorded(seconds: i64) -> LiquidityHistory {
    let (mut book, snapshot) = BusyBook::open();
    let mut history = LiquidityHistory::new(CaptureConfig {
        price_grouping: Decimal::new(5, 1),
        ..CaptureConfig::default()
    });
    history.install_snapshot(0, 1, snapshot).unwrap();
    for step in 1..=seconds * 1_000 / BusyBook::UPDATE_MS {
        history
            .apply_delta(step * BusyBook::UPDATE_MS, &book.update())
            .unwrap();
    }
    history
}

#[test]
fn the_default_caps_keep_two_hours_of_a_busy_crypto_book() {
    let caps = CaptureConfig::default();
    assert!(DEFAULT_RETENTION_MS as usize > TWO_HOURS_S * 1_000);
    let seconds = 120;
    let history = recorded(seconds);
    let (display_share, exact_share) = caps.history_byte_split();
    let (runs, records) = (history.archived_run_count(), history.exact.archived.len());
    for (what, held, rate, least) in [
        ("display runs", runs, BUSY_RUNS_PER_S, 9),
        ("exact records", records, BUSY_CHANGES_PER_S, 9),
    ] {
        let measured = held / seconds as usize;
        assert!(measured * 10 > rate * least, "{what}: {measured} a second");
    }
    let hours_kept = |cap: usize, a_second: usize| cap as f64 / a_second as f64 / 3_600.0;
    let per_run = history.archived.bytes().div_ceil(runs);
    let per_record = history.exact.bytes().div_ceil(records);
    for (what, hours) in [
        (
            "run cap",
            hours_kept(caps.max_history_runs, BUSY_RUNS_PER_S),
        ),
        (
            "display bytes",
            hours_kept(display_share, BUSY_RUNS_PER_S * per_run),
        ),
        (
            "exact bytes",
            hours_kept(exact_share, BUSY_CHANGES_PER_S * per_record),
        ),
    ] {
        println!("{what}: {hours:.2} h ({per_run} B a run, {per_record} B a record)");
        assert!(hours > 2.1, "{what} ends the history at {hours:.2} h");
    }
}

/// Release measurement: two and a half hours of the busy book.
///
/// ```sh
/// cargo test --release -p quantick-orderflow-core two_hours_bench -- --ignored --nocapture
/// ```
#[test]
#[ignore = "bench: run in release with --ignored --nocapture"]
fn two_hours_bench() {
    let started = std::time::Instant::now();
    for minutes in [30, 150] {
        let history = recorded(minutes * 60);
        let from = history
            .book_eviction()
            .map_or(0, |cut| cut.retained_from_ms);
        println!(
            "{minutes} min: {} runs, {} records, {} MB, book from {} s, exact from {:?} ms, {:.1} s",
            history.archived_run_count(),
            history.exact.archived.len(),
            history.approximate_history_bytes() / 1_000_000,
            from / 1_000,
            history.exact_evicted_through_ms(),
            started.elapsed().as_secs_f64(),
        );
        for back_ms in [60_000, 1_800_000, 7_200_000] {
            let end = minutes * 60_000;
            let read = std::time::Instant::now();
            let runs = history.runs_intersecting(end - back_ms, end).count();
            println!(
                "  read {back_ms} ms back: {runs} runs in {:?}",
                read.elapsed()
            );
        }
    }
}
