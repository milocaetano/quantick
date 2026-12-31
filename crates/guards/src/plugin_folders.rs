//! What a plugin built into quantick may link: `plugin-api` and general
//! libraries, so its folder can leave the repository whole.
//!
//! A folder under `plugins/` is built in when its manifest belongs to this
//! workspace, that is, has no `[workspace]` table of its own; the others are
//! programs apart. [`crate::graph`] runs [`check`] with the crates' own edges,
//! and [`crate::headless`] scans the source as it does a headless crate's.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::manifest;
use crate::walk;

/// The one crate that links the built-in plugins, a line each.
const REGISTERS_THEM: &str = "control-handlers";

/// The contract, as a manifest under `plugins/` spells its path.
const CONTRACT: &str = "../crates/plugin-api";

/// The toolkit and the runtime, as a part of a package's name: `egui-phosphor`
/// is the toolkit too.
const REFUSED: &[&str] = &["egui", "eframe", "tokio"];

/// The plugins compiled into quantick today. The list only shrinks.
const COMPILED_IN: &[&str] = &["plugins/trade-notes", "plugins/trading-lock"];

const RULE: &str = "crates/plugin-api/src/lib.rs: a plugin links this crate and no other";

/// What the guard asks for when a plugin links more than it may.
pub const REMEDY: &str = "A plugin built into quantick links `plugin-api` and general libraries only: no other crate \
     of quantick's in any table, no UI toolkit and no async runtime; it inherits each version and \
     the lints from the root manifest. Ask for what is missing as plain data through a door of \
     `crates/plugin-api`, which quantick answers.";

/// The sentence a new crate or compiled-in plugin is refused with.
pub(crate) const GUIDE: &str = "build it as a plugin: docs/plugins/README.md";

/// What the guard asks for when one is added.
pub(crate) const REMEDY_NEW: &str = "A new broker, data source or feature is not a new `feed-*` \
     or `broker-*` crate, nor a plugin compiled into quantick. Make it a folder under `plugins/`, \
     run apart, as docs/plugins/README.md says.";

/// The built-in plugins' folders, `plugins/<name>`, sorted, and what of them
/// could not be read.
pub(crate) fn built_in(root: &Path) -> (Vec<(String, String)>, Vec<Finding>) {
    if matches!(root.join("plugins").try_exists(), Ok(false)) {
        return (Vec::new(), Vec::new());
    }
    let (folders, missed) = walk::folders(root, "plugins");
    let findings = missed.iter().map(walk::Missed::finding).collect();
    let manifests = folders.into_iter().filter_map(|folder| {
        let text = fs::read_to_string(root.join(&folder).join("Cargo.toml")).ok()?;
        let apart = text.lines().any(|line| line.trim() == "[workspace]");
        (!apart).then_some((folder, text))
    });
    (manifests.collect(), findings)
}

/// Whether the crate `name` may name the path dependency `sibling`, a plugin.
pub(crate) fn may_link(name: &str, sibling: &str) -> bool {
    // A folder deeper down is one `built_in` does not read.
    let folder = sibling.strip_prefix("../plugins/");
    name == REGISTERS_THEM && folder.is_some_and(|folder| !folder.contains('/'))
}

/// Every dependency of a built-in plugin past what it may link.
pub(crate) fn check(root: &Path) -> Vec<Finding> {
    let (plugins, mut findings) = built_in(root);
    for (folder, text) in plugins {
        if !COMPILED_IN.contains(&folder.as_str()) {
            findings.push(Finding::new(
                format!("{folder}/Cargo.toml: a new plugin compiled into quantick — {GUIDE}"),
                REMEDY_NEW,
            ));
        }
        let mut found = |what: String| {
            let line = format!("{folder}/Cargo.toml: {what} — {RULE}");
            findings.push(Finding::new(line, REMEDY));
        };
        for dependency in manifest::read(root, &text) {
            let (key, package) = (&dependency.key, &dependency.package);
            let ours = dependency.sibling.is_some() || package.starts_with("quantick-");
            if ours {
                if dependency.sibling.as_deref() != Some(CONTRACT) {
                    found(format!("depends on `{package}`"));
                }
                continue;
            }
            if !dependency.inherits() {
                found(format!("`{key}` states a version of its own"));
            }
            let mut parts = [key, package].into_iter().flat_map(|n| n.split(['-', '_']));
            if parts.any(|part| REFUSED.contains(&part)) {
                found(format!("depends on `{package}`, a toolkit or a runtime"));
            }
        }
        let lints = manifest::entries_in(&text, |header| header == "[lints]");
        if !(lints.iter()).any(|(key, value)| key == "workspace" && value == "true") {
            found("does not inherit the workspace lints".to_owned());
        }
    }
    findings
}

#[cfg(test)]
#[path = "plugin_folders_tests.rs"]
mod plugin_folders_tests;
