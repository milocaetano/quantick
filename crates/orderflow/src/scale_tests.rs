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
