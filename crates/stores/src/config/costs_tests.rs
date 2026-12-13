use super::*;

fn feed(tables: &str) -> FeedConfig {
    toml::from_str(&format!(
        "id = \"b3\"\nname = \"B3\"\nprovider = \"metatrader\"\n\
             symbols = [\"WINZ26\", \"WDOZ26\"]\n{tables}"
    ))
    .expect("test feed parses")
}

fn dec(text: &str) -> Decimal {
    text.parse().expect("test decimal")
}

#[test]
fn a_family_key_prices_its_contracts_in_the_widget_tick() {
    let feed = feed(
        "symbol_widgets = { \"WIN*\" = { tick = \"5\" } }\n\
             symbol_costs = { \"WIN*\" = { commission = \"0.25\", slippage_ticks = 1, \
             conservative_limits = true } }",
    );
    feed.validate_costs().expect("valid costs");
    assert_eq!(
        feed.fill_costs("WINZ26"),
        FillCosts::new(
            Commission::PerContract(dec("0.25")),
            1,
            Some(dec("5")),
            true
        )
        .expect("valid costs")
    );
    assert!(
        feed.fill_costs("WDOZ26") == FillCosts::default(),
        "an undeclared asset is free"
    );
}

#[test]
fn a_notional_commission_needs_no_tick() {
    let feed = feed(
        "symbol_costs = { \"WDOZ26\" = { commission = \"0.0004\", \
             commission_basis = \"notional\" } }",
    );
    feed.validate_costs().expect("valid costs");
    assert_eq!(
        feed.fill_costs("WDOZ26"),
        FillCosts::new(Commission::PerNotional(dec("0.0004")), 0, None, false)
            .expect("valid costs")
    );
}

#[test]
fn a_family_key_takes_its_own_tick_even_where_an_exact_widget_entry_has_none() {
    let feed = feed(
        "symbol_widgets = { \"WIN*\" = { tick = \"5\" }, \"WINZ26\" = { big_trade_min = 50000 } }\n\
             symbol_costs = { \"WIN*\" = { slippage_ticks = 1 } }",
    );
    feed.validate_costs().expect("valid costs");
    assert_eq!(
        feed.fill_costs("WINZ26"),
        FillCosts::new(Commission::Free, 1, Some(dec("5")), false).expect("valid costs"),
        "never silently free"
    );
}

#[test]
fn slippage_without_a_widget_tick_is_refused_at_load() {
    let error = feed("symbol_costs = { \"WINZ26\" = { slippage_ticks = 2 } }")
        .validate_costs()
        .expect_err("slippage needs a tick");
    assert!(error.to_string().contains("symbol_widgets"), "{error}");
}

#[test]
fn a_bad_commission_and_an_unknown_key_are_refused_at_load() {
    assert!(
        feed("symbol_costs = { \"WINZ26\" = { commission = \"-1\" } }")
            .validate_costs()
            .is_err()
    );
    assert!(
        feed("symbol_costs = { \"WINZ26\" = { commission = \"cheap\" } }")
            .validate_costs()
            .is_err()
    );
    assert!(
        feed("symbol_costs = { \"PETR4\" = { commission = \"1\" } }")
            .validate_costs()
            .is_err()
    );
}
