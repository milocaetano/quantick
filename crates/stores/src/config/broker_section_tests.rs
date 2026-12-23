//! The `[broker.metatrader]` section as the config file reads it.

use super::loading::parse;
use super::*;
use quantick_sources::config::VenueGrant;

#[test]
fn the_broker_section_is_read_and_off_unless_it_says_otherwise() {
    let shipped = parse(
        EMBEDDED_DEFAULT,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("the shipped config parses");
    assert_eq!(
        shipped.broker.metatrader,
        MetaTraderBrokerSettings::default()
    );
    assert!(
        !shipped.broker.metatrader.enabled,
        "a real broker stays off until enabled"
    );
    assert!(!shipped.broker.metatrader.allow_agent_orders);
    assert_eq!(shipped.broker.enabled_venue(), None);

    let text = r#"
        default_feed = "mt"
        default_symbol = "WIN$N"
        [[feeds]]
        id = "mt"
        name = "MetaTrader 5"
        provider = "metatrader"
        symbols = ["WIN$N"]
        [broker.metatrader]
        enabled = true
        exec_port = 9300
        magic = 42
        deviation_points = 5
        allow_agent_orders = true
        halt_file = "desk/kill-switch.halt"
    "#;
    let config = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap();
    assert_eq!(
        config.broker.metatrader,
        MetaTraderBrokerSettings {
            enabled: true,
            exec_port: 9300,
            magic: 42,
            deviation_points: 5,
            allow_agent_orders: true,
            halt_file: Some("desk/kill-switch.halt".into()),
            ..MetaTraderBrokerSettings::default()
        }
    );
    assert_eq!(config.broker.enabled_venue(), Some(VenueGrant::MetaTrader));

    let clash = text.replace("exec_port = 9300", "exec_port = 9100");
    let refused = parse(&clash, ConfigSource::Embedded, &AddedSymbols::default());
    assert!(
        refused.is_err(),
        "the execution port may not be a feed port"
    );
    let misspelt = text.replace("enabled = true", "enable = true");
    assert!(parse(&misspelt, ConfigSource::Embedded, &AddedSymbols::default()).is_err());
}

/// A plugin feed whose chart is the continuous `WINFUT`, a MetaTrader feed
/// whose chart is `WIN$N`, and an execution plugin trading `WING27` for both.
const PLUGIN_VENUE: &str = r#"
    default_feed = "tape"
    default_symbol = "WINFUT"
    [[feeds]]
    id = "tape"
    name = "Plugin tape"
    provider = "plugin"
    plugin_id = "example-tape"
    symbols = ["WINFUT"]
    asset_families = ["WIN*"]
    [[feeds]]
    id = "mt"
    name = "MetaTrader 5"
    provider = "metatrader"
    symbols = ["WIN$N"]
    asset_families = ["WIN*"]
    [broker.plugins.example-broker]
    enabled = true
    [broker.plugins.example-broker.symbols]
    WINFUT = { symbol = "WING27", tick = "5", until = "2027-02-17" }
    "WIN$N" = { symbol = "WING27", tick = "5" }
"#;

fn plugin_venue(text: &str) -> Result<AppConfig, ConfigError> {
    parse(text, ConfigSource::Embedded, &AddedSymbols::default())
}

/// The trading lock keys the day by this asset, so both charts share one
/// loss limit.
#[test]
fn a_plugin_chart_and_a_metatrader_chart_of_one_market_share_the_lock_asset() {
    let config = plugin_venue(PLUGIN_VENUE).expect("both feeds declare the family");
    for (feed, symbol) in [
        ("tape", "WINFUT"),
        ("tape", "WING27"),
        ("mt", "WIN$N"),
        ("mt", "WING27"),
    ] {
        assert_eq!(config.market_asset(feed, symbol), "WIN*", "{feed} {symbol}");
    }
}

#[test]
fn a_grant_for_an_invalid_plugin_id_is_refused_even_when_off() {
    let text = format!("{PLUGIN_VENUE}\n[broker.plugins.Bad_Id]\n");
    let error = plugin_venue(&text).expect_err("an invalid id").to_string();
    assert!(error.contains("[broker.plugins]"), "{error}");
    assert!(error.contains("Bad_Id"), "{error}");
}

#[test]
fn a_map_that_changes_asset_is_refused_naming_both_symbols() {
    let tape = r#"symbols = ["WINFUT"]
    asset_families = ["WIN*"]"#;
    let mt = r#"symbols = ["WIN$N"]
    asset_families = ["WIN*"]"#;
    let cases: [(&str, &str, &str, &[&str]); 6] = [
        (
            "the plugin feed declares no family",
            tape,
            r#"symbols = ["WINFUT"]"#,
            &["'WINFUT'", "'WING27'", "feed 'tape'"],
        ),
        (
            "the MetaTrader feed declares no family",
            mt,
            r#"symbols = ["WIN$N"]"#,
            &["'WIN$N'", "'WING27'", "feed 'mt'"],
        ),
        (
            "the contract is another market's",
            r#"WINFUT = { symbol = "WING27""#,
            r#"WINFUT = { symbol = "WDOG27""#,
            &["'WINFUT'", "'WDOG27'", "'WIN*'"],
        ),
        (
            "the feeds spell the family differently",
            tape,
            r#"symbols = ["WINFUT"]
    asset_families = ["WI*"]"#,
            &["'WING27'", "'WI*'", "'WIN*'", "feed 'tape'", "feed 'mt'"],
        ),
        (
            "a second feed offers the chart symbol without the family",
            "[broker.plugins.example-broker]",
            r#"[[feeds]]
    id = "other"
    name = "Other tape"
    provider = "plugin"
    plugin_id = "other-tape"
    symbols = ["WINFUT"]
    [broker.plugins.example-broker]"#,
            &["'WINFUT'", "'WING27'", "feed 'other'"],
        ),
        (
            "no feed offers the chart symbol",
            r#""WIN$N" = {"#,
            r#""WIN@N" = {"#,
            &["'WIN@N'", "'WING27'", "no [[feeds]] entry"],
        ),
    ];
    for (row, from, to, named) in cases {
        assert!(PLUGIN_VENUE.contains(from), "{row}: nothing to change");
        let text = PLUGIN_VENUE.replace(from, to);
        let error = plugin_venue(&text).expect_err(row).to_string();
        for name in named {
            assert!(error.contains(name), "{row}: {error}");
        }
        let off = text.replace("enabled = true", "enabled = false");
        assert!(plugin_venue(&off).is_ok(), "{row}: a plugin that is off");
    }
}
