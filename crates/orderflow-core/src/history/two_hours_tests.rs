//! How long the default caps keep the busiest crypto book measured. An hour
//! is the guarantee, on every asset; two and a margin is what they give.
use super::fixtures::{BUSY_CHANGES_PER_S, BUSY_RUNS_PER_S, BusyBook};
use super::{Aggression, BookHeld, HeldLimit, LiquidityHistory};
use crate::capture::{CaptureConfig, DEFAULT_RETENTION_MS};
use rust_decimal::Decimal;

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
    const { assert!(DEFAULT_RETENTION_MS > 2 * 60 * 60 * 1_000) };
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
    // The prints share the display side's bytes: a full count of them too.
    let prints = caps.max_aggressions * size_of::<Aggression>();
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
            hours_kept(display_share - prints, BUSY_RUNS_PER_S * per_run),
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

/// A feed gap ends the runs and marks the time without book; it takes
/// nothing held before it, nor does the snapshot that ends it.
#[test]
fn a_gap_keeps_the_book_held_before_it() {
    let mut history = recorded(60);
    let before = history.runs_intersecting(0, 60_000).count();
    let (_, snapshot) = BusyBook::open();
    history.mark_gap(60_000, "transport_closed").unwrap();
    history.install_snapshot(75_000, 2, snapshot).unwrap();
    assert_eq!(history.runs_intersecting(0, 60_000).count(), before);
    let gaps: Vec<_> = (history.coverage_gaps())
        .map(|gap| (gap.start_ms, gap.end_ms))
        .collect();
    assert_eq!(gaps, [(60_000, Some(75_000))]);
    let held = |span_ms, limit| Some(BookHeld { span_ms, limit });
    assert_eq!(history.book_held(), held(75_000, HeldLimit::Start));
}

/// The span held is told with what ended it: the setting, or a cap.
#[test]
fn the_held_book_names_its_limit() {
    let base = CaptureConfig {
        price_grouping: Decimal::new(5, 1),
        ..CaptureConfig::default()
    };
    let rows = [
        (30_000, base.max_history_runs, HeldLimit::Retention),
        (base.retention_ms, 5_000, HeldLimit::Memory),
        (30_000, 5_000, HeldLimit::Memory),
    ];
    for (retention_ms, max_history_runs, limit) in rows {
        let mut history = recorded(60);
        let config = CaptureConfig {
            retention_ms,
            max_history_runs,
            ..base.clone()
        };
        history.update_config(config).unwrap();
        let held = history.book_held().unwrap();
        assert_eq!(
            held.limit, limit,
            "{retention_ms} ms, {max_history_runs} runs"
        );
        assert_eq!(held.span_ms == 30_000, limit == HeldLimit::Retention);
    }
    // Retention passed a whole segment and stands in the gap after it: the
    // book begins at the snapshot, later than retention does.
    let mut history = recorded(10);
    history.mark_gap(10_000, "transport_closed").unwrap();
    let (_, snapshot) = BusyBook::open();
    history.install_snapshot(50_000, 2, snapshot).unwrap();
    let config = CaptureConfig {
        retention_ms: 30_000,
        ..base
    };
    history.update_config(config).unwrap();
    let held = BookHeld {
        span_ms: 0,
        limit: HeldLimit::Retention,
    };
    assert_eq!(history.book_held(), Some(held));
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

/// Megabytes this process holds, as Windows counts them.
fn private_mb() -> f64 {
    let ask = format!(
        "(Get-Process -Id {}).PrivateMemorySize64",
        std::process::id()
    );
    let answer = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &ask])
        .output()
        .unwrap();
    let bytes = String::from_utf8(answer.stdout).unwrap();
    bytes.trim().parse::<f64>().unwrap() / 1e6
}

/// Release measurement: the process with one book two and a half hours in,
/// then with nine of them.
#[test]
#[ignore = "bench: run in release with --ignored --nocapture"]
fn books_memory_bench() {
    let empty = private_mb();
    let book = recorded(150 * 60);
    println!(
        "one book: {:.0} MB of process, {} MB accounted, {} runs, held {:?}",
        private_mb() - empty,
        book.approximate_history_bytes() / 1_000_000,
        book.archived_run_count(),
        book.book_held(),
    );
    let more = vec![book.clone(); 8];
    println!("nine books: {:.0} MB of process", private_mb() - empty);
    drop((book, more));
}

/// Release measurement: one update's cost while the book grows and while
/// every update evicts, the packing of a block included.
#[test]
#[ignore = "bench: run in release with --ignored --nocapture"]
fn append_and_evict_bench() {
    for (what, max_history_runs) in [("growing", usize::MAX), ("evicting", 1_000_000)] {
        let (mut book, snapshot) = BusyBook::open();
        let mut history = LiquidityHistory::new(CaptureConfig {
            price_grouping: Decimal::new(5, 1),
            max_history_runs,
            ..CaptureConfig::default()
        });
        history.install_snapshot(0, 1, snapshot).unwrap();
        let mut laps = Vec::new();
        for step in 1..=80 * 60 * 10 {
            let delta = book.update();
            let started = std::time::Instant::now();
            history
                .apply_delta(step * BusyBook::UPDATE_MS, &delta)
                .unwrap();
            laps.push(started.elapsed().as_secs_f64() * 1e6);
        }
        // The last ten minutes: past the cap where there is one.
        let mut laps = laps.split_off(laps.len() - 6_000);
        laps.sort_by(f64::total_cmp);
        println!(
            "{what}: median {:.0} us, p95 {:.0}, worst {:.0} ({} runs, {} evicted)",
            laps[laps.len() / 2],
            laps[laps.len() * 95 / 100],
            laps[laps.len() - 1],
            history.archived_run_count(),
            history.counters().runs_evicted,
        );
    }
}
