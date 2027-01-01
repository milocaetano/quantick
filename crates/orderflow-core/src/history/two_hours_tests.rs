//! How long the default caps keep the busiest crypto book measured
//! ([`BusyBook`], synthetic). An hour is the guarantee, on every asset; two
//! and a margin is what they give.
use super::fixtures::{BUSY_RUNS_PER_S, BusyBook};
use super::{Aggression, BookHeld, HeldLimit, LiquidityHistory};
use crate::capture::{CaptureConfig, DEFAULT_RETENTION_MS};
use rust_decimal::Decimal;

/// `seconds` of the busy book under the default caps, updated every
/// `every_ms`.
fn recorded_every(seconds: i64, every_ms: i64) -> LiquidityHistory {
    let (mut book, snapshot) = BusyBook::open();
    let mut history = LiquidityHistory::new(CaptureConfig {
        price_grouping: Decimal::new(5, 1),
        ..CaptureConfig::default()
    });
    history.install_snapshot(0, 1, snapshot).unwrap();
    for step in 1..=seconds * 1_000 / every_ms {
        history
            .apply_delta(step * every_ms, &book.update())
            .unwrap();
    }
    history
}

fn recorded(seconds: i64) -> LiquidityHistory {
    recorded_every(seconds, BusyBook::UPDATE_MS)
}

#[test]
fn the_default_caps_keep_two_hours_of_a_busy_crypto_book() {
    let caps = CaptureConfig::default();
    const { assert!(DEFAULT_RETENTION_MS > 2 * 60 * 60 * 1_000) };
    let seconds = 120;
    let history = recorded(seconds);
    let runs = history.archived_run_count();
    let measured = runs / seconds as usize;
    assert!(
        measured * 10 > BUSY_RUNS_PER_S * 9,
        "{measured} runs a second"
    );
    // The prints share the bytes: a full count of them too.
    let prints = caps.max_aggressions * size_of::<Aggression>();
    let hours_kept = |cap: usize, a_second: usize| cap as f64 / a_second as f64 / 3_600.0;
    let per_run = history.archived.bytes().div_ceil(runs);
    let run_bytes = caps.max_history_bytes - prints;
    for (what, hours) in [
        (
            "run cap",
            hours_kept(caps.max_history_runs, BUSY_RUNS_PER_S),
        ),
        ("bytes", hours_kept(run_bytes, BUSY_RUNS_PER_S * per_run)),
    ] {
        println!("{what}: {hours:.2} h ({per_run} B a run)");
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

/// Retention cuts from the newest event: a print ahead of the book must not
/// make that cut read as a cap's.
#[test]
fn a_print_ahead_of_the_book_leaves_retention_the_limit() {
    let mut history = recorded(60);
    let config = CaptureConfig {
        price_grouping: Decimal::new(5, 1),
        retention_ms: 30_000,
        ..CaptureConfig::default()
    };
    history.update_config(config).unwrap();
    history.record_aggression(&quantick_engine::Trade {
        agg_id: 1,
        timestamp_ms: 60_005,
        price: Decimal::from(BusyBook::TOUCH),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    });
    let held = history.book_held().unwrap();
    assert_eq!((held.span_ms, held.limit), (29_995, HeldLimit::Retention));
}

/// Release measurement: the busy book and a quiet one (a tenth of the
/// updates), synthetic. It reads only what the history had before it packed
/// its runs, so it runs on both sides of that change.
///
/// ```sh
/// cargo test --release -p quantick-orderflow-core two_hours_bench -- --ignored --nocapture
/// ```
#[test]
#[ignore = "bench: run in release with --ignored --nocapture"]
fn two_hours_bench() {
    for (what, every_ms, minutes) in [("busy", 100, 20), ("busy", 100, 150), ("quiet", 1_000, 150)]
    {
        let started = std::time::Instant::now();
        let history = recorded_every(minutes * 60, every_ms);
        let updates = minutes * 60_000 / every_ms;
        let end = minutes * 60_000;
        let from = history
            .book_eviction()
            .map_or(0, |cut| cut.retained_from_ms);
        println!(
            "{what} {minutes} min: {} runs, {:.1} MB, {:.1} min held, {:.1} us an update (book built included)",
            history.archived_run_count(),
            history.approximate_history_bytes() as f64 / 1e6,
            (end - from) as f64 / 60_000.0,
            started.elapsed().as_secs_f64() * 1e6 / updates as f64,
        );
        // A screen at the live edge, one half way back (a pan), then wider.
        for (name, back_ms, width_ms) in [
            ("newest 1 min", 0, 60_000),
            ("1 min, 10 min back", 600_000, 60_000),
            ("newest 20 min", 0, 1_200_000),
            ("all held", 0, end),
        ] {
            let until = end - back_ms;
            let read = std::time::Instant::now();
            let runs = history.runs_intersecting(until - width_ms, until).count();
            println!("  read {name}: {runs} runs in {:?}", read.elapsed());
        }
    }
}
