use super::*;

#[test]
fn filter_wins_over_precision_and_lot_size_for_the_exact_instrument() {
    let body = r#"{"symbols":[{"symbol":"ETHUSDT","filters":[{"filterType":"PRICE_FILTER","tickSize":"1"}]},{"symbol":"BTCUSDT","pricePrecision":2,"filters":[{"filterType":"LOT_SIZE","stepSize":"0.001"},{"filterType":"PRICE_FILTER","tickSize":"0.10"}]}]}"#;
    assert_eq!(price_step(body, "BTCUSDT"), Ok(Decimal::new(1, 1)));
    assert!(price_step(body, "BTCUSDT.p").is_err());
}

#[test]
fn absent_invalid_or_disabled_filters_are_errors_not_inferred_steps() {
    for filter in [
        r#"{"filterType":"LOT_SIZE"}"#,
        r#"{"filterType":"PRICE_FILTER"}"#,
        r#"{"filterType":"PRICE_FILTER","tickSize":"0"}"#,
        r#"{"filterType":"PRICE_FILTER","tickSize":"-1"}"#,
        r#"{"filterType":"PRICE_FILTER","tickSize":"bad"}"#,
    ] {
        let body = format!(r#"{{"symbols":[{{"symbol":"BTCUSDT","filters":[{filter}]}}]}}"#);
        assert!(price_step(&body, "BTCUSDT").is_err());
    }
}
