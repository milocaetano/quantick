use super::*;
use crate::Side;
use std::str::FromStr as _;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

fn trade(price: &str, qty: &str, side: Side) -> Trade {
    Trade {
        agg_id: 0,
        timestamp_ms: 0,
        price: dec(price),
        quantity: dec(qty),
        side,
    }
}

#[test]
#[should_panic(expected = "bar threshold must be > 0")]
fn rejects_zero_notional() {
    let _ = DollarBarBuilder::new(Decimal::ZERO);
}

#[test]
fn measure_is_price_times_quantity() {
    let t = trade("36000.10", "0.005", Side::Buy);
    assert_eq!(DollarMeasure.of(&t), dec("180.00050"));
}

#[test]
fn notional_accumulation_is_exact() {
    // Ten 0.1 notionals sum to exactly 1.0 in Decimal and close on the tenth trade; f64 would not.
    let f64_sum: f64 = (0..10).map(|_| 1.0_f64 * 0.1_f64).sum();
    assert!(f64_sum < 1.0, "f64 drifts below 1.0: {f64_sum}");

    let mut b = DollarBarBuilder::new(dec("1.0"));
    for _ in 0..9 {
        assert!(
            b.push(&trade("1.0", "0.1", Side::Buy)).is_none(),
            "0.9 notional has not reached 1.0"
        );
    }
    let bar = b
        .push(&trade("1.0", "0.1", Side::Buy))
        .expect("the tenth trade brings exact notional to 1.0");
    assert_eq!(bar.trade_count, 10);
}
