//! The sidecar's additions reaching the catalogue on the next load.

use super::*;

fn scratch(name: &str) -> std::path::PathBuf {
    crate::scratch::thread_dir("symbols-reload").join(format!("{name}.toml"))
}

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
    let mut config = crate::config::AppConfig {
        default_feed: "binance".to_owned(),
        default_symbol: "TESTUSDT".to_owned(),
        feeds: vec![crate::config::FeedConfig::new(
            "binance",
            "Binance",
            crate::config::ProviderKind::Binance,
            &["TESTUSDT", "ETHUSDT"],
        )],
        metatrader: Default::default(),
        broker: Default::default(),
        paper: Default::default(),
        deals: Default::default(),
        history: Default::default(),
    };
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
