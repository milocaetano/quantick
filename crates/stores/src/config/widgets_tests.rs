use super::*;

fn feed(widgets: &str) -> FeedConfig {
    toml::from_str(&format!(
        "id = \"b3\"\nname = \"B3\"\nprovider = \"metatrader\"\n\
             symbols = [\"WINZ26\", \"WDOZ26\"]\nsymbol_widgets = {widgets}\n"
    ))
    .expect("fixture feed")
}

#[test]
fn a_family_key_sets_up_its_contracts_and_others_take_the_defaults() {
    let feed = feed(
        "{ \"WIN*\" = { tick = \"5\", notional_unit = \"quote\", \
             big_trade_presets = [500000, 2000000] } }",
    );
    let win = feed.widget_setup("WINZ26");
    assert_eq!(win.tick(), Some(Decimal::from(5)));
    assert_eq!(feed.widget_tick("WINZ26"), Some(Decimal::from(5)));
    assert_eq!(feed.widget_tick("WDOZ26"), None);
    assert_eq!(win.notional_unit, NotionalKind::Quote);
    assert_eq!(win.big_trade_min(), 500_000);
    assert!(win.merge_fills);
    assert_eq!(feed.widget_setup("WDOZ26"), WidgetSetup::default());
    assert!(feed.validate_widgets().is_ok());
}

#[test]
fn a_bad_tick_or_a_key_matching_nothing_is_refused() {
    assert!(
        feed("{ \"WIN*\" = { tick = \"-1\" } }")
            .validate_widgets()
            .is_err()
    );
    assert!(feed("{ \"BTC\" = { } }").validate_widgets().is_err());
    assert!(
        feed("{ \"WIN*\" = { big_trade_presets = [] } }")
            .validate_widgets()
            .is_err()
    );
}

#[test]
fn a_big_trades_minimum_is_one_of_its_positive_presets() {
    for (widgets, refusal) in [
        (
            "{ \"WIN*\" = { big_trade_min = 100 } }",
            "none of its presets",
        ),
        (
            "{ \"WIN*\" = { big_trade_presets = [0, 5] } }",
            "no positive",
        ),
    ] {
        let error = feed(widgets).validate_widgets().unwrap_err();
        assert!(error.to_string().contains(refusal), "{widgets}: {error}");
    }
}
