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
    assert_eq!(shipped.broker.launch_venue(), None);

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
    assert_eq!(config.broker.launch_venue(), Some(VenueGrant::MetaTrader));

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

/// The block on the execution plugin the config grants.
fn block_of(config: &AppConfig, feed: &str, symbol: &str) -> Option<String> {
    let venue = config.broker.granted_venues().pop();
    config.execution_block(venue.as_ref(), feed, symbol)
}

/// The blocks of the charts the map names, each beside its feed and symbol.
fn blocks(config: &AppConfig) -> Vec<(&str, &str, Option<String>)> {
    let charts = config.feeds.iter().flat_map(|feed| {
        let symbols = feed.symbols.iter();
        symbols.map(move |symbol| (feed.id.as_str(), symbol.as_str()))
    });
    charts
        .map(|(feed, symbol)| (feed, symbol, block_of(config, feed, symbol)))
        .collect()
}

#[test]
fn a_map_that_changes_asset_blocks_its_charts_and_the_config_still_loads() {
    /// What to change, and each blocked chart's feed with what its sentence
    /// names; every other chart stays free.
    type Row<'a> = (&'a str, &'a str, &'a str, &'a [(&'a str, &'a [&'a str])]);

    let config = plugin_venue(PLUGIN_VENUE).expect("a good map");
    assert!(blocks(&config).iter().all(|(.., block)| block.is_none()));

    let tape = r#"symbols = ["WINFUT"]
    asset_families = ["WIN*"]"#;
    let mt = r#"symbols = ["WIN$N"]
    asset_families = ["WIN*"]"#;
    let cases: [Row<'_>; 7] = [
        (
            "the plugin feed declares no family",
            tape,
            r#"symbols = ["WINFUT"]"#,
            &[("tape", &["'WINFUT'", "'WING27'", "feed 'tape'"])],
        ),
        (
            "the MetaTrader feed declares no family",
            mt,
            r#"symbols = ["WIN$N"]"#,
            &[("mt", &["'WIN$N'", "'WING27'", "feed 'mt'"])],
        ),
        (
            "the contract is another market's",
            r#"WINFUT = { symbol = "WING27""#,
            r#"WINFUT = { symbol = "WDOG27""#,
            &[("tape", &["'WINFUT'", "'WDOG27'", "'WIN*'"])],
        ),
        (
            "the feeds spell the family differently, so each would keep its own limit",
            tape,
            r#"symbols = ["WINFUT"]
    asset_families = ["WI*"]"#,
            &[
                ("tape", &["'WINFUT'", "'WING27'", "'WI*'", "'WIN*'", "'mt'"]),
                ("mt", &["'WIN$N'", "'WING27'", "'WI*'", "'WIN*'", "'tape'"]),
            ],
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
            &[("other", &["'WINFUT'", "'WING27'", "feed 'other'"])],
        ),
        (
            "two feeds chart the contract itself, one without the family",
            r#""WIN$N" = { symbol = "WING27", tick = "5" }"#,
            r#"WING27 = { symbol = "WING27", tick = "5" }
    [[feeds]]
    id = "other"
    name = "Other tape"
    provider = "plugin"
    plugin_id = "other-tape"
    symbols = ["WING27"]"#,
            &[
                ("tape", &["'WINFUT'", "'WING27'", "'WIN*'", "'other'"]),
                ("mt", &["not in"]),
                ("other", &["'WING27'", "'WIN*'", "'tape'"]),
            ],
        ),
        (
            "the map names a symbol the chart does not",
            r#""WIN$N" = {"#,
            r#""WIN@N" = {"#,
            &[("mt", &["not in"])],
        ),
    ];
    for (row, from, to, blocked) in cases {
        assert!(PLUGIN_VENUE.contains(from), "{row}: nothing to change");
        let text = PLUGIN_VENUE.replace(from, to);
        let config = plugin_venue(&text).expect(row);
        for (feed, symbol, block) in blocks(&config) {
            let named = blocked.iter().find(|(id, _)| *id == feed);
            assert_eq!(
                block.is_some(),
                named.is_some(),
                "{row}: {feed} {symbol}: {block:?}"
            );
            let sentence = block.unwrap_or_default();
            for name in named.into_iter().flat_map(|(_, names)| *names) {
                assert!(sentence.contains(name), "{row}: {feed}: {sentence}");
            }
        }
        let off = text.replace("enabled = true", "enabled = false");
        let off = plugin_venue(&off).expect(row);
        let none = blocks(&off).iter().all(|(.., block)| block.is_none());
        assert!(none, "{row}: a plugin that is off");
    }
}

/// With MetaTrader granted too, its feed charting the contract is compared,
/// mapped or not: that venue would keep a second limit under another asset.
#[test]
fn a_granted_terminal_feed_keying_the_contract_apart_blocks_the_plugin_charts() {
    let text = PLUGIN_VENUE.replace(
        "[broker.plugins.example-broker]\n",
        "[[feeds]]\n    id = \"other\"\n    name = \"Terminal\"\n    \
         provider = \"metatrader\"\n    symbols = [\"WING27\"]\n    \
         [broker.plugins.example-broker]\n",
    );
    assert_ne!(text, PLUGIN_VENUE);
    let off = plugin_venue(&text).expect("loads");
    assert_eq!(
        block_of(&off, "tape", "WINFUT"),
        None,
        "no terminal granted"
    );
    let both = format!("{text}    [broker.metatrader]\n    enabled = true\n");
    let both = plugin_venue(&both).expect("both venues may be granted");
    let block = block_of(&both, "tape", "WINFUT").expect("two assets");
    for name in ["'WIN*'", "'WING27'", "feed 'other'"] {
        assert!(block.contains(name), "{block}");
    }
}

/// A chart outlives its feed's offer: a removed symbol's tab keeps streaming,
/// and a recording is on no feed at all.
#[test]
fn a_chart_its_feed_does_not_offer_is_blocked() {
    let config = plugin_venue(PLUGIN_VENUE).expect("a good map");
    for (feed, symbol) in [("mt", "WINFUT"), ("replay", "WINFUT")] {
        let block = block_of(&config, feed, symbol).expect(feed);
        for name in [feed, "'WINFUT'", "'WING27'", "does not offer"] {
            assert!(block.contains(name), "{feed}: {block}");
        }
    }
}

#[test]
fn removing_a_mapped_symbol_blocks_that_chart_only_and_the_app_still_opens() {
    let text = format!("{PLUGIN_VENUE}    WINH27 = {{ symbol = \"WING27\", tick = \"5\" }}\n");
    let file = crate::scratch::ScratchFile::new("broker-section", "symbols.toml");
    let mut config = plugin_venue(&text).expect("a map may name a symbol not added yet");
    let mut added = AddedSymbols::default();
    let mut catalog = crate::symbol_catalog::SymbolCatalog {
        config: &mut config,
        added: &mut added,
        path: &file,
    };
    let others_free = |config: &AppConfig| {
        for (feed, symbol) in [("tape", "WINFUT"), ("mt", "WIN$N")] {
            assert_eq!(block_of(config, feed, symbol), None, "{feed}");
        }
    };

    catalog.add("tape", "WINH27").expect("an addition");
    assert_eq!(block_of(catalog.config, "tape", "WINH27"), None);
    others_free(catalog.config);

    catalog.remove("tape", "WINH27").expect("a removal");
    assert!(block_of(catalog.config, "tape", "WINH27").is_some());
    others_free(catalog.config);

    let reopened = parse_config_source(&text, &ConfigSource::Embedded, &file)
        .expect("a removed symbol never stops the launch");
    assert!(block_of(&reopened, "tape", "WINH27").is_some());
    others_free(&reopened);
}

const CEDRO_MANIFEST: &str = include_str!("../../../../plugins/cedro/plugin.toml");

/// `text` loaded as a launch does, with the plugin `manifest` installed.
fn launched_with(text: &str, manifest: &str) -> AppConfig {
    let home = crate::scratch::ScratchDir::new("broker-section-home");
    let plugin = home.join("plugins").join("installed");
    std::fs::create_dir_all(&plugin).expect("the plugin folder");
    let path = plugin.join(crate::plugins::PLUGIN_MANIFEST_FILE);
    std::fs::write(path, manifest).expect("the manifest");
    let mut config = plugin_venue(text).expect("the config loads");
    let installed = config.load_installed_plugins_from_home(Some(home.to_path_buf()));
    assert_eq!(installed.len(), 1, "the plugin is found and valid");
    config
}

/// The shipped config, which has no `[[feeds]]` entry for the Cedro plugin,
/// with an execution plugin trading `WING27` for its `WINFUT`.
fn shipped_with_a_map() -> String {
    format!(
        "{EMBEDDED_DEFAULT}\n[broker.plugins.example-broker]\nenabled = true\n\
         [broker.plugins.example-broker.symbols]\n\
         WINFUT = {{ symbol = \"WING27\", tick = \"5\" }}\n"
    )
}

#[test]
fn an_installed_plugin_shares_the_lock_asset_of_the_built_in_feed() {
    let config = launched_with(&shipped_with_a_map(), CEDRO_MANIFEST);
    assert_eq!(block_of(&config, "cedro-crystal", "WINFUT"), None);
    for (plugin, built_in) in [("WINFUT", "WIN$N"), ("WDOFUT", "WDO$N")] {
        assert_eq!(
            config.market_asset("cedro-crystal", plugin),
            config.market_asset("metatrader-b3", built_in),
            "{plugin}"
        );
    }
}

#[test]
fn an_installed_plugin_without_families_is_blocked_and_the_config_still_loads() {
    let old: String = CEDRO_MANIFEST
        .lines()
        .filter(|line| !line.starts_with("asset_families"))
        .map(|line| format!("{line}\n"))
        .collect();
    assert_ne!(old.lines().count(), CEDRO_MANIFEST.lines().count());
    let config = launched_with(&shipped_with_a_map(), &old);
    let block = block_of(&config, "cedro-crystal", "WINFUT");
    let block = block.expect("two assets");
    for name in ["'WINFUT'", "'WING27'", "'cedro-crystal'", "asset_families"] {
        assert!(block.contains(name), "{block}");
    }
}

#[test]
fn a_feeds_entry_that_declares_families_wins_over_its_plugins_manifest() {
    let manifest = CEDRO_MANIFEST.replace("cedro-crystal", "example-tape");
    let silent = PLUGIN_VENUE.replacen("asset_families = [\"WIN*\"]", "", 1);
    let own = PLUGIN_VENUE.replacen("[\"WIN*\"]", "[\"WI*\"]", 1);
    for (row, text, families) in [
        ("an entry with its own", own, vec!["WI*"]),
        ("an entry with none", silent, vec!["WIN*", "WDO*"]),
    ] {
        let config = launched_with(&text, &manifest);
        let tape = config.feed("tape").expect("the entry");
        assert_eq!(tape.asset_families, families, "{row}");
        let mt = config.feed("mt").expect("another provider's entry");
        assert_eq!(mt.asset_families, ["WIN*"], "{row}");
    }
}
