use serde_json::json;

use super::*;
use crate::test_support::{FakeAccess, FakeWindow, run_call};

#[test]
fn each_built_in_plugin_is_listed_with_its_doors_and_calls() {
    let (mut host, mut access) = ((), FakeAccess::default());
    let actor = FakeWindow::assistant();
    let run = run_call::<PluginListInput, ()>;
    let listed = run(&mut host, &mut access, &actor, &json!({})).expect("it reads");
    assert_eq!(
        listed,
        json!({ "plugins": [{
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
        }] })
    );
    assert!(run(&mut host, &mut access, &actor, &json!({ "id": "x" })).is_err());
    assert!(access.events.is_empty());
}
