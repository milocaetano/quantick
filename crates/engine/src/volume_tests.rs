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
fn rejects_zero_units() {
    let _ = VolumeBarBuilder::new(Decimal::ZERO);
}

#[test]
fn units_reports_configured_threshold() {
    assert_eq!(VolumeBarBuilder::new(dec("5.0")).units(), dec("5.0"));
}

#[test]
fn closes_when_quantity_reaches_the_threshold() {
    let mut b = VolumeBarBuilder::new(dec("5"));
    assert!(b.push(&trade("100.0", "2.0", Side::Buy)).is_none());
    assert!(b.push(&trade("100.0", "2.0", Side::Buy)).is_none());
    let bar = b
        .push(&trade("100.0", "1.0", Side::Buy))
        .expect("reaches 5.0");
    assert_eq!(bar.volume(), dec("5.0"));
    assert_eq!(bar.trade_count, 3);
}
