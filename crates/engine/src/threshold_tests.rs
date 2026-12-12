use super::*;
use crate::Side;
use std::str::FromStr as _;

/// Test measure: accumulate traded quantity, enough to exercise the boundary rule.
struct QtyMeasure;
impl Measure for QtyMeasure {
    fn of(&self, trade: &Trade) -> Decimal {
        trade.quantity
    }
}

fn trade(qty: &str) -> Trade {
    Trade {
        agg_id: 0,
        timestamp_ms: 0,
        price: Decimal::from_str("100.0").unwrap(),
        quantity: Decimal::from_str(qty).unwrap(),
        side: Side::Buy,
    }
}

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

#[test]
#[should_panic(expected = "bar threshold must be > 0")]
fn rejects_non_positive_threshold() {
    let _ = ThresholdBarBuilder::new(Decimal::ZERO, QtyMeasure);
}

#[test]
fn a_single_trade_crossing_the_threshold_closes_a_whole_trade_bar() {
    // Threshold 10, one 25-unit trade: not split; one bar overshooting to 25.
    let mut b = ThresholdBarBuilder::new(dec("10"), QtyMeasure);
    let bar = b
        .push(&trade("25"))
        .expect("the crossing trade closes a bar");
    assert_eq!(bar.trade_count, 1, "the whole trade, not a fragment");
    assert_eq!(bar.volume(), dec("25"), "overshoot kept, not split at 10");
    assert!(
        b.partial().is_none(),
        "accumulator reset: no partial afterwards"
    );
}

#[test]
fn overshoot_is_not_carried_into_the_next_bar() {
    // 3 + 4 + 5 crosses 10 on the third trade; the next starts from zero, not from the overshoot.
    let mut b = ThresholdBarBuilder::new(dec("10"), QtyMeasure);
    assert!(b.push(&trade("3")).is_none());
    assert!(b.push(&trade("4")).is_none());
    let first = b.push(&trade("5")).expect("closes on the crossing trade");
    assert_eq!(first.volume(), dec("12"), "12 = 3+4+5, whole trades");
    assert_eq!(first.trade_count, 3);

    // A fresh 9-unit trade must not close a bar; a carried overshoot (2 + 9) would.
    assert!(
        b.push(&trade("9")).is_none(),
        "next bar started from zero, so 9 < 10 does not close"
    );
    assert_eq!(b.partial().unwrap().volume(), dec("9"));
}

#[test]
fn extreme_measure_saturates_and_closes_without_panicking() {
    // A quantity near Decimal::MAX must not panic: it saturates, crosses the threshold, closes.
    let mut b = ThresholdBarBuilder::new(dec("10"), QtyMeasure);
    let huge = Trade {
        agg_id: 0,
        timestamp_ms: 0,
        price: Decimal::from_str("1.0").unwrap(),
        quantity: Decimal::MAX,
        side: Side::Buy,
    };
    let bar = b.push(&huge).expect("the saturated measure closes the bar");
    assert_eq!(bar.trade_count, 1);
    // The bar's own volume also saturates rather than panicking.
    assert_eq!(bar.volume(), Decimal::MAX);
}
