use super::*;
use crate::Side;
use std::str::FromStr as _;

fn trade(agg_id: u64, ts: i64, price: &str, qty: &str, side: Side) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: ts,
        price: Decimal::from_str(price).unwrap(),
        quantity: Decimal::from_str(qty).unwrap(),
        side,
    }
}

#[test]
#[should_panic(expected = "tick bar size N must be >= 1")]
fn rejects_zero_size() {
    let _ = TickBarBuilder::new(0);
}

#[test]
fn size_reports_configured_n() {
    assert_eq!(TickBarBuilder::new(7).size(), 7);
}

#[test]
fn n1_closes_every_trade() {
    let mut b = TickBarBuilder::new(1);
    let bar = b.push(&trade(1, 10, "100.0", "1.0", Side::Buy)).unwrap();
    assert_eq!(bar.trade_count, 1);
    assert_eq!(bar.close, Decimal::from_str("100.0").unwrap());
    assert!(b.partial().is_none(), "no partial right after a close");
}

#[test]
fn partial_accumulates_mid_stream() {
    let mut b = TickBarBuilder::new(3);
    assert!(b.push(&trade(1, 10, "100.0", "1.0", Side::Buy)).is_none());
    assert!(b.push(&trade(2, 20, "101.0", "2.0", Side::Sell)).is_none());
    let p = b.partial().expect("bar forming");
    assert_eq!(p.trade_count, 2);
    assert_eq!(p.high, Decimal::from_str("101.0").unwrap());
    assert_eq!(p.low, Decimal::from_str("100.0").unwrap());
    assert_eq!(p.buy_volume, Decimal::from_str("1.0").unwrap());
    assert_eq!(p.sell_volume, Decimal::from_str("2.0").unwrap());
    assert_eq!(p.open_time, 10);
    assert_eq!(p.close_time, 20);
}

/// Alternative bars are not on a clock, so the only way to know whether the
/// next print closes the bar is to ask the rule that closes it.
#[test]
fn progress_counts_toward_the_close_and_starts_over_after_it() {
    let mut b = TickBarBuilder::new(3);
    let progress = |b: &TickBarBuilder| {
        let p = b.progress().expect("a tick bar runs toward a fixed count");
        (p.done, p.target)
    };
    assert_eq!(progress(&b), (Decimal::ZERO, Decimal::from(3)));
    b.push(&trade(1, 10, "100.0", "1.0", Side::Buy));
    assert_eq!(progress(&b), (Decimal::ONE, Decimal::from(3)));
    b.push(&trade(2, 20, "101.0", "2.0", Side::Sell));
    assert_eq!(progress(&b), (Decimal::from(2), Decimal::from(3)));
    // The third trade closes the bar, and the count starts over.
    assert!(b.push(&trade(3, 30, "101.0", "1.0", Side::Buy)).is_some());
    assert_eq!(progress(&b), (Decimal::ZERO, Decimal::from(3)));
}
