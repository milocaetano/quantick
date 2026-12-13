use super::*;
use core::str::FromStr;

#[test]
fn buyer_maker_maps_to_sell_aggressor() {
    assert_eq!(Side::from_buyer_is_maker(true), Side::Sell);
    assert_eq!(Side::from_buyer_is_maker(false), Side::Buy);
}

#[test]
fn side_tokens_round_trip_naming() {
    assert_eq!(Side::Buy.as_str(), "buy");
    assert_eq!(Side::Sell.as_str(), "sell");
}

#[test]
fn opposite_flips_each_side() {
    assert_eq!(Side::Buy.opposite(), Side::Sell);
    assert_eq!(Side::Sell.opposite(), Side::Buy);
}

#[test]
fn notional_is_exact() {
    let t = Trade {
        agg_id: 1,
        timestamp_ms: 1_700_000_000_000,
        price: Decimal::from_str("36000.10").unwrap(),
        quantity: Decimal::from_str("0.005").unwrap(),
        side: Side::Buy,
    };
    // 36000.10 * 0.005 = 180.00050 exactly (no float drift).
    assert_eq!(t.notional(), Decimal::from_str("180.00050").unwrap());
}

#[test]
fn notional_saturates_instead_of_panicking_on_overflow() {
    // A print near Decimal::MAX must not panic a dollar-bar builder: the product saturates.
    let t = Trade {
        agg_id: 1,
        timestamp_ms: 0,
        price: Decimal::MAX,
        quantity: Decimal::from(2),
        side: Side::Buy,
    };
    assert_eq!(t.notional(), Decimal::MAX);
}
