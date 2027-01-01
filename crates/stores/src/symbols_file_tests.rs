//! The sidecar's additions reaching the catalogue on the next load.

use super::symbols_file_inline_tests::scratch;
use super::*;

/// (b) The point of writing it: the next launch has it. Proven without
/// restarting, by loading a config through the same path `load` uses.
#[test]
fn a_recorded_symbol_is_in_the_catalog_on_the_next_load() {
    let path = scratch("reload");
    let _ = std::fs::remove_file(&path);
    let mut added = AddedSymbols::default();
    added.add("binance", "WINQ26");
    save(&path, &added).expect("the scratch file is writable");

    let reloaded = load(&path);
    let mut config = crate::config::AppConfig::with_feeds(
        "binance",
        "TESTUSDT",
        vec![crate::config::FeedConfig::new(
            "binance",
            "Binance",
            "binance",
            &["TESTUSDT", "ETHUSDT"],
        )],
    );
    config.merge_added_symbols(&reloaded);

    assert!(
        config
            .feed("binance")
            .expect("the feed")
            .symbols
            .iter()
            .any(|symbol| symbol == "WINQ26"),
        "a restart finds the contract the user added"
    );
    assert!(config.validate().is_ok(), "and the merged catalog is valid");
    let _ = std::fs::remove_file(&path);
}

/// The markets opened lately outlive the session, newest first and few, and a
/// file from before they were kept still loads.
#[test]
fn the_opened_markets_are_kept_newest_first_and_few() {
    let path = scratch("opened");
    std::fs::write(&path, "version = 1\n[feeds]\nbinance = [\"SOLUSDT\"]\n")
        .expect("the scratch file is writable");
    let mut added = load(&path);
    assert!(added.opened().is_empty() && added.contains("binance", "SOLUSDT"));

    for symbol in ["A", "B", "C", "D", "E", "F", "G", "H", "I", "B"] {
        added.remember_opened("binance", symbol);
    }
    assert!(!added.remember_opened("binance", "B"), "already first");
    save(&path, &added).expect("the scratch file is writable");

    let reloaded = load(&path);
    let symbols: Vec<&str> = reloaded.opened().iter().map(|(_, s)| s.as_str()).collect();
    assert_eq!(symbols, ["B", "I", "H", "G", "F", "E", "D", "C"]);
}
