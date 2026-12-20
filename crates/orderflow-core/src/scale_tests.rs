use super::*;
use std::str::FromStr as _;

fn dec(value: &str) -> Decimal {
    Decimal::from_str(value).unwrap()
}

#[test]
fn prints_on_one_level_within_the_window_are_one_cluster() {
    let mut scale = SessionScale::new(Decimal::ONE, 1_000);
    scale.record(0, dec("100"), dec("3"), Side::Buy);
    scale.record(500, dec("100.4"), dec("2"), Side::Buy);
    // Same native bucket, same side, inside the window: one cluster of 5.
    assert_eq!(scale.max(), dec("5"));
    assert_eq!(scale.p99(), dec("5"));
    // Outside the window: a new cluster, and the old sum stays counted.
    scale.record(2_000, dec("100"), dec("7"), Side::Buy);
    assert_eq!(scale.max(), dec("7"));
    scale.record(2_100, dec("100"), dec("1"), Side::Sell);
    // The opposite side never joins: a sell opens its own cluster of 1
    // instead of growing the buy cluster to 8.
    assert_eq!(scale.max(), dec("7"));
    assert_eq!(scale.clusters(), 3);
}

#[test]
fn raw_mode_keeps_every_print_its_own_cluster() {
    let mut scale = SessionScale::new(Decimal::ONE, 0);
    scale.record(0, dec("100"), dec("3"), Side::Buy);
    scale.record(1, dec("100"), dec("2"), Side::Buy);
    assert_eq!(scale.max(), dec("3"));
}

#[test]
fn p99_matches_the_projections_rank_rule() {
    // 100 distinct clusters, quantities 1..=100: rank ceil(9900/100) = 99.
    let mut scale = SessionScale::new(Decimal::ONE, 0);
    for value in 1..=100u32 {
        scale.record(
            i64::from(value),
            Decimal::from(value),
            Decimal::from(value),
            Side::Buy,
        );
    }
    assert_eq!(scale.p99(), dec("99"));
    assert_eq!(scale.max(), dec("100"));
    // Small sets degenerate to the maximum, exactly as the rank does.
    let mut small = SessionScale::new(Decimal::ONE, 0);
    for value in [dec("2"), dec("50")] {
        small.record(0, dec("100"), value, Side::Sell);
    }
    assert_eq!(small.p99(), dec("50"));
}

#[test]
fn a_growing_open_cluster_is_recounted_not_double_counted() {
    let mut scale = SessionScale::new(Decimal::ONE, 1_000);
    scale.record(0, dec("100"), dec("3"), Side::Buy);
    scale.record(100, dec("100"), dec("3"), Side::Buy);
    // One cluster of 6 — not a 3 and a 6.
    assert_eq!(scale.max(), dec("6"));
    assert_eq!(scale.p99(), dec("6"));
    assert_eq!(scale.clusters(), 1);
}

#[test]
fn dust_never_moves_the_scale() {
    let mut scale = SessionScale::new(Decimal::ONE, 0);
    scale.record(0, dec("100"), Decimal::ZERO, Side::Buy);
    scale.record(0, dec("100"), dec("-1"), Side::Buy);
    assert_eq!(scale.max(), Decimal::ZERO);
    assert_eq!(scale.p99(), Decimal::ZERO);
}

#[test]
fn a_minute_totals_both_sides_of_one_level() {
    let mut scale = SummaryScale::new(Decimal::ONE);
    scale.record(1_000, dec("100"), dec("3"));
    scale.record(59_000, dec("100.7"), dec("2"));
    // Same bucket, same minute, sides irrelevant: one total of 5.
    assert_eq!(scale.max(), dec("5"));
    // The next minute opens a new total; the old one stays counted.
    scale.record(61_000, dec("100"), dec("1"));
    assert_eq!(scale.max(), dec("5"));
    // A different level totals apart even inside the same minute.
    scale.record(61_500, dec("105"), dec("9"));
    assert_eq!(scale.max(), dec("9"));
}

#[test]
fn the_busiest_minute_is_a_ratchet() {
    let mut scale = SummaryScale::new(Decimal::ONE);
    scale.record(0, dec("100"), dec("40"));
    // Hours later the tape is quiet; the anchor from the loud minute
    // still stands.
    scale.record(7_200_000, dec("100"), dec("1"));
    assert_eq!(scale.max(), dec("40"));
}

#[test]
fn a_cold_scale_reads_live_and_a_warm_one_steps_only_past_the_hysteresis() {
    let mut scale = SessionScale::new(Decimal::ONE, 0);
    for index in 0..99 {
        scale.record(index, dec("100"), dec("10"), Side::Buy);
    }
    assert_eq!(
        scale.p99_at(0),
        dec("10"),
        "a cold scale reads its live P99"
    );
    for index in 99..192 {
        scale.record(index, dec("100"), dec("10"), Side::Buy);
    }
    // Warm at 100 clusters: the reference is logged from here on, every 32nd.
    for (time_ms, quantity) in [(200, "11"), (300, "10.5")] {
        for step in 0..100 {
            scale.record(time_ms + step, dec("100"), dec(quantity), Side::Buy);
        }
    }
    // 11 sits inside the ~14% band around 10: the reference held.
    assert_eq!(scale.p99(), dec("11"));
    assert_eq!(
        scale.p99_at(i64::MAX),
        dec("10"),
        "a breathing tape keeps the reference"
    );
    for step in 0..400 {
        scale.record(500 + step, dec("100"), dec("20"), Side::Buy);
    }
    let stepped_at = (500..900)
        .find(|time_ms| scale.p99_at(*time_ms) == dec("20"))
        .expect("doubling the tape moves the reference");
    assert_eq!(
        scale.p99_at(stepped_at - 1),
        dec("10"),
        "the past keeps its reference"
    );
    assert_eq!(scale.p99_at(150), dec("10"));
}

#[test]
fn a_new_reference_reaches_only_marks_begun_after_the_newest_print() {
    for (row, burst_ms) in [("same millisecond", 1_000), ("late print", 900)] {
        let mut scale = SessionScale::new(Decimal::ONE, 0);
        for _ in 0..128 {
            scale.record(1_000, dec("100"), dec("10"), Side::Buy);
        }
        // A print ten times bigger, stamped at or before the newest print.
        for _ in 0..32 {
            scale.record(burst_ms, dec("100"), dec("100"), Side::Buy);
        }
        for time_ms in [burst_ms - 1, 1_000, 1_001] {
            assert_eq!(
                scale.max_at(time_ms),
                dec("10"),
                "{row}: {time_ms} keeps its reference"
            );
        }
        assert_eq!(
            scale.max_at(1_002),
            dec("100"),
            "{row}: the new one takes force later"
        );
    }
}
