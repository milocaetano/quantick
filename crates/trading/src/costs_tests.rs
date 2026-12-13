use super::*;

fn dec(text: &str) -> Decimal {
    text.parse().expect("test decimal")
}

#[test]
fn the_default_is_free_and_fills_on_a_touch() {
    let costs = FillCosts::default();
    assert_eq!(
        costs.round_trip_fees(dec("100"), dec("105"), dec("3")),
        Decimal::ZERO
    );
    assert_eq!(costs.slipped(Side::Buy, dec("100")), dec("100"));
    assert!(costs.limit_reached(Side::Buy, dec("100"), dec("100")));
    assert!(costs.limit_reached(Side::Sell, dec("100"), dec("100")));
}

#[test]
fn a_per_contract_commission_charges_each_side_by_quantity() {
    let costs =
        FillCosts::new(Commission::PerContract(dec("1.25")), 0, None, false).expect("valid costs");
    assert_eq!(costs.side_fee(dec("120000"), dec("2")), dec("2.5"));
    assert_eq!(
        costs.round_trip_fees(dec("1"), dec("9"), dec("2")),
        dec("5")
    );
}

#[test]
fn a_notional_commission_charges_each_side_on_its_own_price() {
    let costs =
        FillCosts::new(Commission::PerNotional(dec("0.001")), 0, None, false).expect("valid costs");
    // 0.001 × (100 × 2) + 0.001 × (110 × 2)
    assert_eq!(
        costs.round_trip_fees(dec("100"), dec("110"), dec("2")),
        dec("0.42")
    );
}

#[test]
fn slippage_moves_a_fill_against_its_side() {
    let costs = FillCosts::new(Commission::Free, 2, Some(dec("0.5")), false).expect("valid costs");
    assert_eq!(costs.slipped(Side::Buy, dec("100")), dec("101"));
    assert_eq!(costs.slipped(Side::Sell, dec("100")), dec("99"));
}

#[test]
fn a_conservative_limit_needs_a_print_one_tick_through() {
    let costs = FillCosts::new(Commission::Free, 0, Some(dec("5")), true).expect("valid costs");
    assert!(!costs.limit_reached(Side::Buy, dec("100"), dec("100")));
    assert!(!costs.limit_reached(Side::Buy, dec("100"), dec("96")));
    assert!(costs.limit_reached(Side::Buy, dec("100"), dec("95")));
    assert!(!costs.limit_reached(Side::Sell, dec("100"), dec("104")));
    assert!(costs.limit_reached(Side::Sell, dec("100"), dec("105")));
}

#[test]
fn slippage_or_conservative_limits_without_a_tick_are_refused() {
    assert_eq!(
        FillCosts::new(Commission::Free, 1, None, false),
        Err(CostsError::MissingTick)
    );
    assert_eq!(
        FillCosts::new(Commission::Free, 0, Some(Decimal::ZERO), true),
        Err(CostsError::MissingTick)
    );
}

#[test]
fn a_negative_commission_is_refused() {
    assert_eq!(
        FillCosts::new(Commission::PerContract(dec("-1")), 0, None, false),
        Err(CostsError::NegativeCommission)
    );
}
