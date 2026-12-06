//! The catalogue's add and remove rules: a refused edit changes nothing in
//! memory or on disk; an accepted one reaches both.

use super::*;
use crate::config::{FeedConfig, MetaTraderSettings, ProviderKind};
use crate::scratch::ScratchFile;

/// Two MetaTrader feeds, each offering its own symbol, with `US500` mapped
/// to a port: valid as written, and one cross-feed duplicate away from not.
fn two_metatrader_feeds() -> AppConfig {
    let mut ports = std::collections::BTreeMap::new();
    ports.insert("US500".to_string(), 9102_u16);
    AppConfig {
        default_feed: "tickmill".to_string(),
        default_symbol: "US500".to_string(),
        feeds: vec![
            FeedConfig::new(
                "tickmill",
                "MetaTrader 5 — Tickmill",
                ProviderKind::MetaTrader,
                &["US500"],
            ),
            FeedConfig::new(
                "b3",
                "MetaTrader 5 — B3",
                ProviderKind::MetaTrader,
                &["WIN$N"],
            ),
        ],
        broker: Default::default(),
        metatrader: MetaTraderSettings {
            ports,
            ..Default::default()
        },
        paper: Default::default(),
        deals: Default::default(),
        history: Default::default(),
    }
}

fn offers(config: &AppConfig, feed_id: &str, symbol: &str) -> bool {
    config
        .feed(feed_id)
        .expect("the feed")
        .symbols
        .iter()
        .any(|offered| offered == symbol)
}

/// Typing `US500` into the B3 feed would make two MetaTrader feeds offer one
/// mapped symbol, a config the app refuses to load. Persisting it used to
/// kill the next launch with an error naming the config file, which was not
/// the file that broke.
#[test]
fn an_addition_the_whole_config_rejects_is_refused_and_writes_nothing() {
    let mut config = two_metatrader_feeds();
    config.validate().expect("the fixture is valid as written");
    let mut added = symbols_file::AddedSymbols::default();
    let file = ScratchFile::new("symbol-catalog", "refused.toml");
    let mut catalog = SymbolCatalog {
        config: &mut config,
        added: &mut added,
        path: &file,
    };

    let reason = catalog
        .add("b3", "US500")
        .expect_err("two metatrader feeds cannot offer one mapped symbol");

    assert!(reason.contains("US500"), "the reason names it: {reason}");
    assert!(!offers(&config, "b3", "US500"), "the catalog is untouched");
    assert!(!added.contains("b3", "US500"), "nothing is remembered");
    assert!(!file.exists(), "and nothing is persisted");
}

#[test]
fn an_accepted_addition_joins_the_catalog_and_the_sidecar() {
    let mut config = two_metatrader_feeds();
    let mut added = symbols_file::AddedSymbols::default();
    let file = ScratchFile::new("symbol-catalog", "accepted.toml");
    let mut catalog = SymbolCatalog {
        config: &mut config,
        added: &mut added,
        path: &file,
    };

    catalog
        .add("tickmill", "WINQ26")
        .expect("a symbol no other feed maps is accepted");

    assert!(offers(&config, "tickmill", "WINQ26"));
    assert!(added.contains("tickmill", "WINQ26"));
    let written = std::fs::read_to_string(&file).expect("the sidecar was written");
    assert!(
        written.contains("WINQ26"),
        "it records the symbol: {written}"
    );
    assert!(
        written.contains("quantick.toml is never modified"),
        "and says the config file is left alone: {written}"
    );
    assert!(
        symbols_file::load(&file).contains("tickmill", "WINQ26"),
        "the next launch reads it back"
    );
}

#[test]
fn a_symbol_the_feed_already_offers_is_refused_by_name() {
    let mut config = two_metatrader_feeds();
    let mut added = symbols_file::AddedSymbols::default();
    let file = ScratchFile::new("symbol-catalog", "duplicate.toml");
    let mut catalog = SymbolCatalog {
        config: &mut config,
        added: &mut added,
        path: &file,
    };

    assert_eq!(
        catalog.add("b3", "WIN$N"),
        Err("MetaTrader 5 — B3 already offers WIN$N".to_owned())
    );
    assert!(!added.contains("b3", "WIN$N"));
    assert!(!file.exists(), "a refusal writes nothing");
}

/// The catalogue refuses a symbol the feed does not list and the feed's last
/// symbol, since a feed with none fails validation. Whether a config symbol
/// may go at all is the palette's rule (`market_list::removal_refusal`).
#[test]
fn a_removal_the_feed_cannot_take_is_refused_and_writes_nothing() {
    let mut config = two_metatrader_feeds();
    let mut added = symbols_file::AddedSymbols::default();
    let file = ScratchFile::new("symbol-catalog", "removal.toml");
    let mut catalog = SymbolCatalog {
        config: &mut config,
        added: &mut added,
        path: &file,
    };

    assert_eq!(
        catalog.remove("b3", "NOPE"),
        Err("MetaTrader 5 — B3 does not list NOPE".to_owned())
    );
    assert!(
        catalog.remove("b3", "WIN$N").is_err(),
        "the last symbol stays"
    );
    assert!(offers(&config, "b3", "WIN$N"));
    assert!(!file.exists(), "a refusal writes nothing");
}
