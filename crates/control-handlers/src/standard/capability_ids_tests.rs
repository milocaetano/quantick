//! Every `*_CAPABILITY_ID` constant names a capability the standard registry
//! registers, so an identifier nothing serves cannot ship looking callable;
//! and every registered capability has one, so a caller can name it.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// The trees that declare capability identifiers, relative to `crates/`.
const DECLARING: &[&str] = &[
    "control/src/annotation.rs",
    "control-handlers/src",
    "control-host/src",
    "control-wire/src",
    "ui-egui/src/control",
];

/// Every production `.rs` file under `path`, test files left out.
fn sources(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        out.push(path.to_owned());
        return;
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(path)
        .expect("a declaring tree is listable")
        .map(|entry| entry.expect("a directory entry reads").path())
        .collect();
    entries.sort();
    for entry in entries {
        let name = entry
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if entry.is_dir() {
            if name != "tests" {
                sources(&entry, out);
            }
        } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") && name != "tests.rs" {
            out.push(entry);
        }
    }
}

/// `(location, id)` for each `const <NAME>_CAPABILITY_ID: &str = "<id>";`
/// line; an alias of another constant names no new identifier.
fn declared() -> Vec<(String, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for tree in DECLARING {
        sources(&crates.join(tree), &mut files);
    }
    let mut ids = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).expect("a declaring file reads");
        for (index, line) in text.lines().enumerate() {
            let Some((name, value)) = line.split_once("_CAPABILITY_ID: &str = \"") else {
                continue;
            };
            if !name.contains("const ") {
                continue;
            }
            let id = value.split('"').next().unwrap_or("").to_owned();
            let at = file.strip_prefix(&crates).unwrap_or(&file).display();
            ids.push((format!("crates/{at}:{}", index + 1), id));
        }
    }
    ids
}

/// A plugin's button reaches a call that is there.
#[test]
fn every_call_a_built_in_plugin_names_is_registered() {
    let contract = super::contract();
    let known: Vec<&str> = (contract.registry().capabilities())
        .map(|call| call.id.as_str())
        .collect();
    for plugin in crate::built_in::PLUGINS {
        for call in plugin.calls {
            assert!(known.contains(call), "{}: {call}", plugin.id);
        }
    }
}

#[test]
fn every_capability_id_constant_is_registered() {
    let contract = super::contract();
    let registered: BTreeSet<String> = contract
        .registry()
        .capabilities()
        .map(|descriptor| descriptor.id.as_str().to_owned())
        .collect();
    let declared = declared();
    assert!(
        declared.len() > 100,
        "the scan found {} constants",
        declared.len()
    );
    let unregistered: Vec<String> = declared
        .iter()
        .filter(|(_, id)| !registered.contains(id))
        .map(|(at, id)| format!("{at}: `{id}`"))
        .collect();
    let named: BTreeSet<&str> = declared.iter().map(|(_, id)| id.as_str()).collect();
    let unnamed: Vec<&str> = registered
        .iter()
        .map(String::as_str)
        .filter(|id| !named.contains(id))
        .collect();
    assert!(
        unregistered.is_empty() && unnamed.is_empty(),
        "declared but never registered:\n  {}\nregistered with no constant: {unnamed:?}",
        unregistered.join("\n  ")
    );
}
