//! Symbols the trader added to the feed of an installed plugin, over whole
//! launches: that feed joins the config only after the file was first read.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_stores::config::{AppConfig, DeclaredLayout};
use quantick_stores::symbol_catalog::SymbolCatalog;
use quantick_stores::symbols_file::{self, SYMBOLS_FILE};
use quantick_stores::ui_state::plan_opening;
use quantick_workspace::arrangement_document::SavedTab;
use quantick_workspace::workspace_document::Workspace;

mod plugin_launch;
use plugin_launch::{home, launch};

/// The block on the execution plugin the config grants.
fn block_of(config: &AppConfig, feed: &str, symbol: &str) -> Option<String> {
    let venue = config.broker.granted_venues().pop();
    config.execution_block(venue.as_ref(), feed, symbol)
}

fn offered<'a>(config: &'a AppConfig, feed: &str) -> &'a [String] {
    &config.feed(feed).expect("the feed").symbols
}

#[test]
fn a_symbol_added_to_an_installed_plugin_survives_a_relaunch_and_its_tab_opens() {
    let home = home("plugin-added-relaunch", "");
    let path = home.join(SYMBOLS_FILE);
    let mut config = launch(&home, "");
    let mut added = symbols_file::load(&path);
    let mut catalog = SymbolCatalog {
        config: &mut config,
        added: &mut added,
        path: &path,
    };
    catalog.add("example-tape", "AAAH9").unwrap();

    let mut config = launch(&home, "");
    assert_eq!(offered(&config, "example-tape"), ["AAA1", "AAAH9"]);
    assert_eq!(offered(&config, "other-tape"), ["BBB1"]);
    let (_, markets) = config.market_catalog(&symbols_file::load(&path));
    let market = markets.iter().find(|market| market.symbol == "AAAH9");
    assert!(market.unwrap().user_added, "it can be removed again");

    let mut saved = Workspace::default();
    let tab = SavedTab::new("example-tape", "AAAH9", DeclaredLayout::Flow, "tick:50");
    saved.tabs.push(tab);
    let opening = plan_opening(saved, &mut config, false, |fraction| fraction).unwrap();
    assert_eq!(
        (opening.feed.id.as_str(), opening.symbol.as_str()),
        ("example-tape", "AAAH9")
    );
    assert!(opening.workspace.parked.is_empty());
}

/// `other-tape` lists no `default_symbols`: every feed still takes edits, its
/// own first symbol included, and all of them are there after a relaunch.
#[test]
fn a_plugin_without_default_symbols_blocks_no_feed() {
    let home = home("plugin-without-symbols", "");
    let manifest = home.join("plugins").join("other-tape").join("plugin.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let silent = text.replace("default_symbols = [\"BBB1\"]\n", "");
    assert_ne!(silent, text);
    std::fs::write(&manifest, silent).unwrap();

    let path = home.join(SYMBOLS_FILE);
    let mut config = launch(&home, "");
    assert!(offered(&config, "other-tape").is_empty());
    let mut added = symbols_file::load(&path);
    let mut catalog = SymbolCatalog {
        config: &mut config,
        added: &mut added,
        path: &path,
    };
    catalog.add("binance", "NEWUSDT").unwrap();
    catalog.add("example-tape", "AAAH9").unwrap();
    let relaunched = launch(&home, "");
    assert_eq!(offered(&relaunched, "example-tape"), ["AAA1", "AAAH9"]);
    catalog.remove("binance", "NEWUSDT").unwrap();
    catalog.add("other-tape", "BBB1").unwrap();

    let relaunched = launch(&home, "");
    assert_eq!(offered(&relaunched, "binance"), ["BTCUSDT", "ETHUSDT"]);
    assert_eq!(offered(&relaunched, "other-tape"), ["BBB1"]);
}

#[test]
fn a_mapped_symbol_added_to_an_installed_plugin_is_not_blocked() {
    let map = "[broker.plugins.example-broker]\nenabled = true\n\
               [broker.plugins.example-broker.symbols]\n\
               AAAH9 = { symbol = \"AAAM9\", tick = \"5\" }\n";
    let without = launch(&home("plugin-added-unmapped", ""), map);
    assert!(block_of(&without, "example-tape", "AAAH9").is_some());

    let home = home("plugin-added-mapped", "example-tape = [\"AAAH9\"]");
    let config = launch(&home, map);
    assert_eq!(block_of(&config, "example-tape", "AAAH9"), None);
}

#[test]
fn a_malformed_addition_costs_only_its_own_feeds_additions() {
    let home = home(
        "plugin-added-malformed",
        "binance = [\"NEWUSDT\"]\nexample-tape = [\"AAAH9\", \" AAAM9 \"]\n\
         other-tape = [\"BBB1\", \"BBBH9\"]",
    );
    let config = launch(&home, "");
    assert_eq!(offered(&config, "example-tape"), ["AAA1"]);
    assert_eq!(offered(&config, "other-tape"), ["BBB1", "BBBH9"]);
    assert_eq!(
        offered(&config, "binance"),
        ["BTCUSDT", "ETHUSDT", "NEWUSDT"]
    );
    assert!(config.validate().is_ok());
}

#[test]
fn an_addition_refused_for_a_declared_feed_does_not_come_back_with_the_plugins() {
    let home = home(
        "plugin-added-refused",
        "binance = [\"NEWUSDT\"]\nbinance-futures = [\"not-canonical\"]\n\
         example-tape = [\"AAAH9\"]",
    );
    let config = launch(&home, "");
    assert_eq!(offered(&config, "binance"), ["BTCUSDT", "ETHUSDT"]);
    assert_eq!(offered(&config, "binance-futures"), ["BTCUSDT.p"]);
    assert_eq!(offered(&config, "example-tape"), ["AAA1", "AAAH9"]);
    assert!(config.validate().is_ok());
}
