use super::*;
use crate::Side;
use rust_decimal::Decimal;
use std::str::FromStr as _;

fn trade(ts: i64, price: &str, side: Side) -> Trade {
    Trade {
        agg_id: 0,
        timestamp_ms: ts,
        price: Decimal::from_str(price).unwrap(),
        quantity: Decimal::from_str("1.0").unwrap(),
        side,
    }
}

#[test]
#[should_panic(expected = "time bar interval must be > 0 ms")]
fn rejects_non_positive_interval() {
    let _ = TimeBarBuilder::new(0);
}

#[test]
fn trades_in_the_same_interval_share_a_bar() {
    let mut b = TimeBarBuilder::new(1000);
    assert!(b.push(&trade(1000, "100.0", Side::Buy)).is_none());
    assert!(b.push(&trade(1999, "101.0", Side::Buy)).is_none());
    assert_eq!(b.partial().unwrap().trade_count, 2);
}

#[test]
fn the_forming_bar_closes_at_its_own_bucket_end() {
    let mut b = TimeBarBuilder::new(60_000);
    assert_eq!(b.closes_at_ms(), None, "no forming bar, no close");
    let _ = b.push(&trade(125_000, "100.0", Side::Buy));
    assert_eq!(b.closes_at_ms(), Some(180_000));
    let _ = b.push(&trade(179_999, "100.0", Side::Buy));
    assert_eq!(b.closes_at_ms(), Some(180_000), "same bucket, same close");
    let _ = b.push(&trade(300_000, "100.0", Side::Buy));
    assert_eq!(
        b.closes_at_ms(),
        Some(360_000),
        "a skipped bucket never counts"
    );
    assert_eq!(b.running_imbalance(), None);
}

#[test]
fn a_later_interval_closes_the_previous_bar() {
    let mut b = TimeBarBuilder::new(1000);
    assert!(b.push(&trade(1500, "100.0", Side::Buy)).is_none());
    let closed = b
        .push(&trade(2500, "101.0", Side::Buy))
        .expect("new interval closes");
    assert_eq!(closed.open_time, 1500);
    assert_eq!(closed.close_time, 1500);
}

#[test]
fn empty_intervals_are_skipped_not_emitted() {
    // Trade at 1500 (bucket 1000), then a jump to 4200 (bucket 4000):
    // buckets 2000 and 3000 are empty and must not produce bars.
    let mut b = TimeBarBuilder::new(1000);
    assert!(b.push(&trade(1500, "100.0", Side::Buy)).is_none());
    let closed = b
        .push(&trade(4200, "103.0", Side::Buy))
        .expect("closes bucket 1000");
    assert_eq!(closed.open_time, 1500, "only the non-empty bucket closed");
    // The forming bar jumps straight to bucket 4000 — no empty bars between.
    assert_eq!(b.partial().unwrap().open_time, 4200);
}

/// The bucket resolved once and cached must cut exactly where the law does for every trade.
#[test]
fn the_cached_bucket_cuts_where_the_law_does() {
    use crate::time_bucket::{CALENDAR_MONTH_MS, DAY_MS, WEEK_MS, time_bucket_start};
    let times: Vec<i64> = (0..400).map(|i| -5 * DAY_MS + i * 37 * 3_600_000).collect();
    for interval in [
        60_000,
        DAY_MS,
        WEEK_MS,
        CALENDAR_MONTH_MS,
        3 * CALENDAR_MONTH_MS,
    ] {
        let mut b = TimeBarBuilder::new(interval);
        let closed: Vec<i64> = times
            .iter()
            .filter_map(|&ts| b.push(&trade(ts, "100.0", Side::Buy)))
            .map(|bar| time_bucket_start(bar.open_time, interval))
            .collect();
        let mut expected: Vec<i64> = times
            .iter()
            .map(|&ts| time_bucket_start(ts, interval))
            .collect();
        expected.dedup();
        expected.pop(); // the forming bar has not closed
        assert_eq!(closed, expected, "{interval}");
    }
}

/// The countdown follows the trades, not a wall clock.
#[test]
fn progress_is_elapsed_trade_time_inside_the_interval() {
    let mut b = TimeBarBuilder::new(1000);
    assert!(b.progress().is_none(), "no bar, nothing to report");
    b.push(&trade(1200, "100.0", Side::Buy));
    let p = b.progress().expect("a time bar runs toward its interval");
    assert_eq!(
        (p.done, p.target),
        (Decimal::from(200), Decimal::from(1000))
    );
    // A later trade in the same bucket moves it; a quiet stretch does not.
    b.push(&trade(1900, "101.0", Side::Buy));
    assert_eq!(b.progress().unwrap().done, Decimal::from(900));
    // The next interval opens a fresh bar and a fresh countdown.
    assert!(b.push(&trade(2100, "101.0", Side::Buy)).is_some());
    assert_eq!(b.progress().unwrap().done, Decimal::from(100));
}
