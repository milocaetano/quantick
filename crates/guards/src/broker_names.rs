//! No production code outside `plugins/` names a broker that is a plugin: a
//! broker is one folder, and quantick has one path for all of them.
//!
//! The names are read from every `plugins/<folder>/plugin.toml`, its `id` and
//! its feeds' ids, so a new plugin is covered the day it arrives. Names and the
//! words of code and strings are compared whatever their case, hyphens and
//! underscores. A name of [`ANYWHERE`] letters or more is found anywhere in a
//! word (`spawn_binance`, `BinanceFeed`); a shorter one, likelier part of an
//! ordinary word, only as a whole word. `cedro-crystal` does not find
//! `crystal`. Comments, tests and `fixtures/` are not read; neither are
//! documents and recorded data. [`ALLOWED`] is every other exception, and an
//! entry that no longer names a broker is a finding.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::walk::{self, Links, Listing};
use crate::{Finding, lex};

/// The length from which a name is found inside a longer word.
const ANYWHERE: usize = 6;

/// The built-in MetaTrader imports, and asks the user to install, a Python
/// package named like its plugin.
const METATRADER: &str =
    "MetaTrader's own until it moves into its plugin: it names its Python package";

/// The files that name a broker and may, each with why. A path ending in `/`
/// is every file under it.
const ALLOWED: &[(&str, &str)] = &[
    (
        "tools/release/build.py",
        "the list of the plugins a release ships",
    ),
    (
        "crates/stores/src/removed_looks.rs",
        "a saved-file migration: a removed look's name, as saved files hold it",
    ),
    (
        "crates/ui-egui/config/feeds.toml",
        "config data: the feeds offered, each naming its plugin",
    ),
    (
        "crates/ui-egui/config/instruments.toml",
        "config data: tick, lot and contract of each venue's markets",
    ),
    (
        "crates/control-handlers/src/test_support.rs",
        "test support, compiled for tests alone",
    ),
    (
        "crates/session/src/tab/test_support.rs",
        "test support, compiled for tests alone",
    ),
    ("bridge/mt5/", METATRADER),
    ("tools/mt5/", METATRADER),
    ("crates/feed-mt5/src/bridge_log.rs", METATRADER),
    ("crates/feed/src/mt5_bridge.rs", METATRADER),
];

/// The folders whose code is read.
const ROOTS: &[&str] = &["crates", "tools", "bridge", "fuzz", ".github"];

/// The extensions read, each with what starts a line of comment in it. Rust is
/// read by [`lex`], which knows its comments.
const CODE: &[(&str, &str)] = &[
    ("rs", "//"),
    ("toml", "#"),
    ("py", "#"),
    ("sh", "#"),
    ("yml", "#"),
    ("yaml", "#"),
    ("ps1", "#"),
    ("iss", ";"),
    ("js", "//"),
    ("ts", "//"),
    ("mq5", "//"),
    ("mqh", "//"),
];

const RULE: &str = "docs/plugins/README.md: quantick never knows a plugin by name";

/// What the guard asks for when code names a broker.
pub const REMEDY: &str = "Ask the plugin's manifest or its `hello` for what tells it apart, and \
     keep the broker's name inside its folder under `plugins/`. A saved file that already holds \
     the name is a migration: list the file in `ALLOWED` of `crates/guards/src/broker_names.rs` \
     with the reason.";

/// A word as names are compared: lower case, no hyphen or underscore.
fn plain(word: &str) -> String {
    let kept = word.chars().filter(|c| !matches!(c, '-' | '_'));
    kept.flat_map(char::to_lowercase).collect()
}

/// Whether `word` names the broker `name`, spelled as [`plain`] does.
fn says(word: &str, name: &str) -> bool {
    let word = plain(word);
    word == name || (name.chars().count() >= ANYWHERE && word.contains(name))
}

/// The `id` of a manifest and of each feed it offers.
fn ids(manifest: &str) -> Vec<String> {
    let mut table = "";
    let mut found = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            table = line;
        } else if matches!(table, "" | "[[feeds]]")
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "id"
            && let Some(id) = value.trim().split(['"', '\'']).nth(1)
        {
            found.push(id.to_owned());
        }
    }
    found
}

/// Every plugin's names, as [`plain`] spells them.
fn names(root: &Path, findings: &mut Vec<Finding>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if matches!(root.join("plugins").try_exists(), Ok(false)) {
        return names;
    }
    let (folders, missed) = walk::folders(root, "plugins");
    findings.extend(missed.iter().map(walk::Missed::finding));
    for folder in folders {
        // A folder built into quantick has no manifest.
        let manifest = format!("{folder}/plugin.toml");
        match fs::read_to_string(root.join(&manifest)) {
            Ok(text) => names.extend(ids(&text).iter().map(|id| plain(id))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => findings.push(walk::Missed::unread(&manifest, &error).finding()),
        }
    }
    names
}

/// The lines of production code of one file, comments taken out.
fn code_lines(text: &str, extension: &str, comment: &str) -> Vec<(usize, String)> {
    if extension == "rs" {
        let bare = lex::without_comments(text);
        let bare: Vec<&str> = bare.lines().collect();
        let kept = lex::production_lines(text).into_iter();
        return kept
            .filter_map(|(number, _)| Some((number, (*bare.get(number - 1)?).to_owned())))
            .collect();
    }
    let lines = text.lines().enumerate();
    lines
        .filter(|(_, line)| !line.trim_start().starts_with(comment))
        .map(|(index, line)| (index + 1, line.to_owned()))
        .collect()
}

/// Whether tests alone read the file at `path`.
fn is_test(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    lex::is_test_file(path)
        || path.split('/').any(|part| part == "fixtures")
        || (name.starts_with("test_") && name.ends_with(".py"))
}

/// Every line of production code that names a broker, and every stale entry of
/// [`ALLOWED`].
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    let names = names(root, &mut findings);
    let mut used = BTreeSet::new();
    let there = |dir: &&&str| !matches!(root.join(dir).try_exists(), Ok(false));
    for dir in ROOTS.iter().filter(there) {
        let listing: Listing =
            walk::files(root, dir, Links::Skip, &walk::outside_target, &|_| true);
        findings.extend(listing.missed.iter().map(walk::Missed::finding));
        for path in listing.files {
            let extension = path.rsplit_once('.').map_or("", |(_, after)| after);
            let Some((_, comment)) = CODE.iter().find(|(known, _)| *known == extension) else {
                continue;
            };
            if is_test(&path) {
                continue;
            }
            let text = match fs::read_to_string(root.join(&path)) {
                Ok(text) => text,
                Err(error) => {
                    findings.push(walk::Missed::unread(&path, &error).finding());
                    continue;
                }
            };
            let allowed = ALLOWED.iter().find(|(entry, _)| {
                path == *entry || (entry.ends_with('/') && path.starts_with(entry))
            });
            for (number, line) in code_lines(&text, extension, comment) {
                let mut words = line.split(|c: char| !(c.is_alphanumeric() || "-_".contains(c)));
                let Some(word) = words.find(|word| names.iter().any(|name| says(word, name)))
                else {
                    continue;
                };
                if let Some((entry, _)) = allowed {
                    used.insert(*entry);
                    break;
                }
                let line = format!("{path}:{number}: names the broker `{word}` — {RULE}");
                findings.push(Finding::new(line, REMEDY));
            }
        }
    }
    // A scratch tree holds none of the listed files.
    let stale = ALLOWED
        .iter()
        .filter(|(entry, _)| root.join(entry).exists() && !used.contains(entry));
    findings.extend(stale.map(|(entry, _)| {
        let line = format!("{entry}: listed in ALLOWED and names no broker: take the entry out");
        Finding::new(line, REMEDY)
    }));
    findings
}

#[cfg(test)]
#[path = "broker_names_tests.rs"]
mod broker_names_tests;
