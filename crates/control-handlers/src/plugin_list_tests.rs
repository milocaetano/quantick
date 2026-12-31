use quantick_stores::plugins::BUILT_IN_PROVIDERS;
use serde_json::json;

use super::*;
use crate::test_support::{FakeAccess, FakeWindow, run_call};

impl Lend<PluginFolders> for Shelf {
    fn lend(&mut self) -> &mut Shelf {
        self
    }
}

#[test]
fn each_built_in_plugin_and_provider_is_listed_with_its_doors_and_calls() {
    let (mut host, mut access) = (Shelf::default(), FakeAccess::default());
    let actor = FakeWindow::assistant();
    let run = run_call::<PluginListInput, Shelf>;
    let listed = run(&mut host, &mut access, &actor, &json!({})).expect("it reads");
    let plugins = listed["plugins"].as_array().expect("a list");
    assert_eq!(listed, json!({ "plugins": plugins }), "nothing beside it");
    let ids: Vec<&str> = plugins
        .iter()
        .filter_map(|one| one["id"].as_str())
        .collect();
    let providers = BUILT_IN_PROVIDERS
        .iter()
        .map(|one| one.manifest().id.as_str());
    let built_in: Vec<&str> = (PLUGINS.iter().map(|plugin| plugin.id))
        .chain(providers)
        .collect();
    assert_eq!(ids, built_in);
    let metatrader = plugins.iter().find(|one| one["id"] == "metatrader");
    assert_eq!(
        metatrader,
        Some(&json!({
            "id": "metatrader",
            "name": "MetaTrader 5",
            "version": env!("CARGO_PKG_VERSION"),
            "on": true,
            "doors": ["market_data", "execution"],
            "calls": [],
        }))
    );
    let lock = plugins.iter().find(|one| one["id"] == "trading-lock");
    assert_eq!(
        lock,
        Some(&json!({
            "id": "trading-lock",
            "name": "Trading lock",
            "version": env!("CARGO_PKG_VERSION"),
            "doors": ["top_bar", "settings", "calls"],
            "calls": [
                "window.open",
                "trade.lock.lock_now",
                "trade.lock.set",
                "trade.lock.restore_last_good",
            ],
        }))
    );
    assert!(run(&mut host, &mut access, &actor, &json!({ "id": "x" })).is_err());
    assert!(access.events.is_empty());
}
