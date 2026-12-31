//! What quantick knows of each provider, one row apiece: the four built in,
//! and a plugin whose manifest names none of the optional facts.

use std::fs;

use quantick_sources::config::{FeedCapabilities, ProviderKind, campaign_page_size};

use super::{AppConfig, ConfigSource, parse_config_source};
use crate::plugins::PLUGIN_MANIFEST_FILE;
use crate::removed_looks::venue_look;
use crate::scratch::ScratchDir;
use crate::symbols_file::AddedSymbols;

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
            wire: "plugin",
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
        assert_eq!(feed.provider.manifest().id, row.wire, "{id}: wire");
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
    assert_eq!(plain.plugin_id.as_deref(), Some("plain"));
    assert_eq!(ProviderKind::Plugin.manifest().chip, 'P');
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
        assert_eq!(feed.plugin_id.as_deref(), Some("pair"), "{id}");
        assert_eq!(venue_look(Some(feed.manifest())), "Crypto default", "{id}");
    }
}
