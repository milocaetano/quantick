//! Every `plugins/*/plugin.toml` in the repository loads as an installed one does.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

use quantick_stores::plugins::{PLUGIN_MANIFEST_FILE, PluginRegistry};

#[test]
fn every_manifest_under_plugins_loads() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    let found = PluginRegistry::discover(&root);
    assert_eq!(found.problems(), Vec::<String>::new());
    let folders = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().path());
    let manifests = folders.filter(|folder| folder.join(PLUGIN_MANIFEST_FILE).is_file());
    assert_eq!(found.installed().len(), manifests.count());
    assert!(!found.installed().is_empty(), "no manifest under {root:?}");
}
