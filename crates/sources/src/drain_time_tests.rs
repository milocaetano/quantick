use super::*;

#[test]
fn an_empty_window_has_no_summary() {
    assert_eq!(DrainTime::default().summary(), None);
}

#[test]
fn one_sample_is_every_percentile() {
    let mut window = DrainTime::default();
    window.record(1_000, 1_007);
    assert_eq!(
        window.summary(),
        Some(DrainTimeSummary {
            p50_ms: 7,
            p99_ms: 7,
            max_ms: 7,
            samples: 1,
            clamped: 0,
        })
    );
}

#[test]
fn percentiles_use_nearest_rank() {
    let mut window = DrainTime::default();
    // Lags 1..=100 in reverse order: insertion order must not matter.
    for ms in (1..=100).rev() {
        window.record(0, ms);
    }
    let summary = window.summary().expect("samples were recorded");
    assert_eq!(
        (summary.p50_ms, summary.p99_ms, summary.max_ms),
        (50, 99, 100)
    );
    assert_eq!(summary.samples, 100);
}

#[test]
fn the_window_keeps_only_the_newest_samples() {
    let mut window = DrainTime::default();
    window.record(0, 9_999);
    for _ in 0..DRAIN_TIME_WINDOW {
        window.record(0, 3);
    }
    let summary = window.summary().expect("samples were recorded");
    assert_eq!(summary.samples, DRAIN_TIME_WINDOW as u64);
    assert_eq!(summary.max_ms, 3, "the oldest outlier was evicted");
}

#[test]
fn a_backwards_stamp_records_zero_and_is_counted() {
    let mut window = DrainTime::default();
    window.record(2_000, 1_990);
    window.record(2_000, 2_004);
    let summary = window.summary().expect("samples were recorded");
    assert_eq!((summary.p50_ms, summary.max_ms), (0, 4));
    assert_eq!(summary.clamped, 1);
}

#[test]
fn a_clamped_sample_leaves_the_count_when_it_leaves_the_window() {
    let mut window = DrainTime::default();
    window.record(2_000, 1_990);
    assert_eq!(window.summary().map(|s| s.clamped), Some(1));
    for _ in 0..DRAIN_TIME_WINDOW {
        window.record(0, 1);
    }
    let summary = window.summary().expect("samples were recorded");
    assert_eq!(
        (summary.samples, summary.clamped),
        (DRAIN_TIME_WINDOW as u64, 0)
    );
}

#[test]
fn clear_starts_a_fresh_window() {
    let mut window = DrainTime::default();
    window.record(0, 1_990);
    window.record(5, 0);
    window.clear();
    assert_eq!(window.summary(), None);
    window.record(0, 2);
    assert_eq!(
        window.summary().map(|s| (s.max_ms, s.clamped)),
        Some((2, 0))
    );
}
