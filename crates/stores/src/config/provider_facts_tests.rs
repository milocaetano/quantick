//! What quantick knows of each provider, one row apiece: the four built in,
//! and a plugin whose manifest names none of the optional facts.

use quantick_sources::config::provider_manifest;
use std::fs;

use quantick_sources::config::{FeedCapabilities, campaign_page_size};

use super::{AppConfig, ConfigSource, DeclaredLayout, parse_config_source};
use crate::plugins::PLUGIN_MANIFEST_FILE;
use crate::removed_looks::venue_look;
use crate::scratch::ScratchDir;
use crate::symbols_file::AddedSymbols;
use crate::ui_state::plan_opening;
use quantick_workspace::arrangement_document::SavedTab;
use quantick_workspace::workspace_document::Workspace;

const EMBEDDED: &str = include_str!("../../../ui-egui/config/feeds.toml");
const NET: &str = "Check this machine's internet connection, then reconnect, or pick another feed.";
const TERMINAL: &str =
    "Check that MetaTrader 5 is running and the QuantickBridge chart is still attached.";
const PLUGIN: &str = "Check that the provider plugin is installed and configured, then reconnect.";

struct Row {
    feed: &'static str,
    wire: &'static str,
    chip: char,
    bridged: bool,
    /// book, paging, candles, aggressor split, native intervals, orders.
    can: [bool; 6],
    recovery: &'static str,
    look: &'static str,
    /// Of a configured page of 2000.
    page: usize,
    counts_deals: bool,
}

const fn crypto(feed: &'static str, chip: char, paging: bool, split: bool) -> Row {
    Row {
        feed,
        wire: feed,
        chip,
        bridged: false,
        can: [true, paging, true, split, true, false],
        recovery: NET,
        look: "Crypto default",
        page: 2_000,
        counts_deals: false,
    }
}

#[test]
fn each_provider_answers_its_own_facts() {
    let rows = [
        crypto("binance", 'B', true, true),
        crypto("binance-futures", 'B', true, true),
        crypto("hyperliquid", 'H', false, false),
        Row {
            feed: "metatrader-b3",
            wire: "metatrader",
            chip: '5',
            bridged: true,
            can: [true, false, false, false, false, true],
            recovery: TERMINAL,
            look: "mini index regions",
            page: 100_000,
            counts_deals: true,
        },
        Row {
            feed: "plain",
            wire: "plain",
            chip: 'Q',
            bridged: false,
            can: [false; 6],
            recovery: PLUGIN,
            look: "mini index regions",
            page: 2_000,
            counts_deals: true,
        },
    ];
    let home = ScratchDir::new("provider-facts");
    let folder = home.join("plugins").join("plain");
    fs::create_dir_all(&folder).expect("the plugin folder");
    let manifest = "schema = 1\nid = \"plain\"\nname = \"Plain\"\nshort_name = \"PL\"\n\
                    chip = \"Q\"\nversion = \"0.1.0\"\ncapabilities = [\"market_data\"]\n\
                    command = [\"plain\"]\ndefault_symbols = [\"ABC\"]\n";
    fs::write(folder.join(PLUGIN_MANIFEST_FILE), manifest).expect("the manifest");
    let added = std::path::Path::new("no-added-symbols.toml");
    let mut config: AppConfig =
        parse_config_source(EMBEDDED, &ConfigSource::Embedded, added).expect("it loads");
    let _ = config.load_installed_plugins_from_home(Some(home.to_path_buf()));
    let (venues, _) = config.market_catalog(&AddedSymbols::default());

    for row in rows {
        let id = row.feed;
        let feed = config.feed(id).expect(id);
        let facts = feed.manifest();
        let venue = venues.iter().find(|venue| venue.feed_id == id).expect(id);
        assert_eq!(feed.provider, row.wire, "{id}: wire");
        assert_eq!((venue.chip, venue.bridged), (row.chip, row.bridged), "{id}");
        let [book, paging, candles, split, native, orders] = row.can;
        let can = FeedCapabilities {
            transport: true,
            book_capture: book,
            history_paging: paging,
            traded_volume: book,
            ohlcv_history: candles,
            ohlcv_aggressor_split: split,
            native_candle_intervals: native,
            order_routing: orders,
            ..FeedCapabilities::none()
        };
        let starts = FeedCapabilities::from(facts.starting_capabilities);
        assert_eq!(starts, can, "{id}: capabilities");
        assert_eq!(facts.recovery_hint, row.recovery, "{id}: recovery");
        assert_eq!(venue_look(Some(facts)), row.look, "{id}: look");
        let page = campaign_page_size(facts.history_page_size, 2_000);
        assert_eq!(page, row.page, "{id}: page");
        assert_eq!(facts.may_count_deals, row.counts_deals, "{id}: deals");
    }
    let plain = config.feed("plain").expect("registered");
    assert_eq!(
        (plain.name.as_str(), &plain.symbols),
        ("Plain", &vec!["ABC".to_owned()])
    );
    assert_eq!(plain.provider, "plain");
    assert_eq!(provider_manifest("absent").chip, 'P');
}

#[test]
fn a_plugin_manifest_offers_its_feeds_and_their_facts() {
    let home = ScratchDir::new("provider-feeds");
    let folder = home.join("plugins").join("pair");
    fs::create_dir_all(&folder).expect("the plugin folder");
    let manifest = "schema = 1\nid = \"pair\"\nname = \"Pair\"\nshort_name = \"PR\"\n\
                    chip = \"R\"\nversion = \"0.1.0\"\ncapabilities = [\"market_data\"]\n\
                    command = [\"pair\"]\nopening_look = \"Crypto default\"\n\
                    [[feeds]]\nid = \"pair-a\"\nname = \"A\"\nsymbols = [\"AAA\"]\n\
                    [[feeds]]\nid = \"pair-b\"\nname = \"B\"\n";
    fs::write(folder.join(PLUGIN_MANIFEST_FILE), manifest).expect("the manifest");
    let added = std::path::Path::new("no-added-symbols.toml");
    let mut config =
        parse_config_source(EMBEDDED, &ConfigSource::Embedded, added).expect("it loads");
    let _ = config.load_installed_plugins_from_home(Some(home.to_path_buf()));
    assert!(config.feed("pair").is_none());
    for (id, name, symbols) in [("pair-a", "A", 1), ("pair-b", "B", 0)] {
        let feed = config.feed(id).expect(id);
        assert_eq!(
            (feed.name.as_str(), feed.symbols.len()),
            (name, symbols),
            "{id}"
        );
        assert_eq!(feed.provider, "pair", "{id}");
        assert_eq!(venue_look(Some(feed.manifest())), "Crypto default", "{id}");
    }
}

/// Each `provider` form a config writes: the id it reads as, or the refusal in
/// the words quantick has always used.
#[test]
fn each_provider_form_reads_as_an_id_or_keeps_its_refusal() {
    const NEEDS_ID: &str = "feed 'a' uses provider = \"plugin\" and must set plugin_id";
    const STRAY_ID: &str =
        "feed 'a' sets plugin_id, which is only valid when provider = \"plugin\"";
    const UNKNOWN: &str = "unknown variant `kraken`, expected one of `binance`, \
                           `binance-futures`, `hyperliquid`, `metatrader`, `plugin`";
    let rows: [(&str, &str, Result<&str, &str>); 13] = [
        ("binance", "", Ok("binance")),
        ("binance-futures", "", Ok("binance-futures")),
        ("hyperliquid", "", Ok("hyperliquid")),
        ("metatrader", "", Ok("metatrader")),
        ("plugin", "cedro-b3", Ok("cedro-b3")),
        ("plugin", "not-installed", Ok("not-installed")),
        ("plugin", "binance", Ok("binance")),
        ("plugin", "plugin", Ok("plugin")),
        ("plugin", "", Err(NEEDS_ID)),
        ("plugin", "Bad_ID", Err("feed 'a' has invalid plugin_id: ")),
        ("binance", "cedro-b3", Err(STRAY_ID)),
        ("binance", "binance", Err(STRAY_ID)),
        ("kraken", "", Err(UNKNOWN)),
    ];
    let added = std::path::Path::new("no-added-symbols.toml");
    for (provider, plugin_id, expected) in rows {
        let symbol = if provider == "binance-futures" {
            "ABC.p"
        } else {
            "ABC"
        };
        let mut text = format!(
            "default_feed = \"a\"\ndefault_symbol = \"{symbol}\"\n[[feeds]]\nid = \"a\"\n\
             name = \"A\"\nsymbols = [\"{symbol}\"]\nprovider = \"{provider}\"\n"
        );
        if !plugin_id.is_empty() {
            text += &format!("plugin_id = \"{plugin_id}\"\n");
        }
        let row = format!("{provider} {plugin_id}");
        let read = parse_config_source(&text, &ConfigSource::Embedded, added);
        match (read, expected) {
            (Ok(config), Ok(id)) => assert_eq!(config.provider_of("a"), Some(id), "{row}"),
            (Err(error), Err(words)) => {
                assert!(error.to_string().contains(words), "{row}: {error}");
            }
            (read, _) => panic!("{row}: {read:?}"),
        }
    }
}

/// A saved workspace whose first tab is on a shipped feed, or on a plugin's,
/// opens on it.
#[test]
fn a_saved_workspace_opens_on_each_feed() {
    let added = std::path::Path::new("no-added-symbols.toml");
    let text = format!(
        "{EMBEDDED}\n[[feeds]]\nid = \"cedro\"\nname = \"Cedro\"\nprovider = \"plugin\"\n\
         plugin_id = \"cedro-crystal\"\nsymbols = [\"WINFUT\"]\n"
    );
    let shipped = parse_config_source(&text, &ConfigSource::Embedded, added).expect("it loads");
    for feed in &shipped.feeds {
        let (id, symbol) = (feed.id.as_str(), feed.symbols[0].as_str());
        let tab = SavedTab::new(id, symbol, DeclaredLayout::Flow, "tick:50");
        let saved = Workspace::new(true, None, 0, vec![tab], None);
        let mut config = shipped.clone();
        let opening = plan_opening(saved, &mut config, false, |split| split).expect(id);
        assert_eq!(opening.feed.id, id);
        assert_eq!(opening.feed.provider, feed.provider, "{id}");
        assert_eq!(opening.symbol, symbol, "{id}");
    }
}
