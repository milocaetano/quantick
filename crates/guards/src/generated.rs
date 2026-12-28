//! The guard that keeps every hook the code reads declared, and Markdown links resolving.
//!
//! # Hooks
//!
//! A `QUANTICK_*` the application **reads** must have a `declare_hooks!` row. The row carries the
//! hook's description, and the macro refuses one without, so nothing here compares the two.
//!
//! # Links
//!
//! The `links` module fails a relative Markdown link, in the entrypoints, `.claude/skills/`,
//! `.agents/` and `docs/`, whose target file is missing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::Finding;
use crate::lex;
use crate::walk::{self, Links, Missed};

mod links;

/// Scan the native capture sites, feed hooks, launch scenarios and headless consumers of
/// captured scenario inputs. The application's registry covers all four.
const HOOK_SOURCE_DIRS: &[&str] = &[
    "crates/ui-egui/src",
    "crates/feed/src",
    "crates/shell-runtime/src",
    "crates/ui-model/src",
];

/// Where the shared not-a-hook table is declared.
const HOOKS_MODULE: &str = "crates/ui-egui/src/hooks.rs";

/// Every violation across the repository.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    check_hooks(root, &mut findings);
    findings.extend(links::check(root));
    findings
}

const REMEDY_HOOKS: &str = "Every `QUANTICK_*` the application reads owes a described \
     `declare_hooks!` row beside the read. A variable under the prefix that is genuinely not a \
     launch hook goes on `NOT_HOOKS` in crates/ui-egui/src/hooks.rs, with the reason.";

/// Every name the source reads must be declared.
fn check_hooks(root: &Path, findings: &mut Vec<Finding>) {
    let allowed = not_hooks(root);
    if allowed.is_empty() {
        findings.push(Finding::new(
            format!(
                "{HOOKS_MODULE}: the `NOT_HOOKS` table is missing or unreadable — the \n                 guard cannot tell a deliberate non-hook from an undeclared one"
            ),
            REMEDY_HOOKS,
        ));
    }
    let (sources, missed) = hook_sources(root);
    findings.extend(missed.iter().map(Missed::finding));
    let declared = declared_hooks(&sources);

    for (name, site) in read_hooks(&sources) {
        if !declared.contains_key(&name) && !allowed.contains(&name) {
            findings.push(Finding::new(
                format!(
                    "{site}: `{name}` is read by the application but no `declare_hooks!` \
                     declares it — it would reach no registry and no reader"
                ),
                REMEDY_HOOKS,
            ));
        }
    }
}

/// Every Rust file under [`HOOK_SOURCE_DIRS`] with its source, sorted by path,
/// and each path that could not be looked at.
fn hook_sources(root: &Path) -> (Vec<(String, String)>, Vec<Missed>) {
    let rust = |path: &str| path.ends_with(".rs");
    let (mut sources, mut missed) = (Vec::new(), Vec::new());
    for dir in HOOK_SOURCE_DIRS {
        let listing = walk::files(root, dir, Links::Follow, &|_| true, &rust);
        missed.extend(listing.missed);
        for file in listing.files {
            match std::fs::read_to_string(root.join(&file)) {
                Ok(source) => sources.push((file, source)),
                Err(error) => missed.push(Missed::unread(&file, &error)),
            }
        }
    }
    sources.sort();
    (sources, missed)
}

/// Every `QUANTICK_*` the shipped application names, with where it names it.
///
/// String literals in production code, which catches the two shapes a read
/// takes here: `env::var("QUANTICK_X")` directly, and the indirection through
/// a `const FOO_ENV: &str = "QUANTICK_X"` that several modules prefer. A name
/// appearing only in a comment is not a read and is not collected.
///
/// Test files and `#[cfg(test)]` items are skipped whole: the variables in them are fixtures, not
/// launch hooks.
fn read_hooks(sources: &[(String, String)]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (relative, source) in sources {
        if lex::is_test_file(relative) {
            continue;
        }
        for (line_number, line) in lex::production_lines(source) {
            for name in literal_hook_names(line) {
                out.entry(name)
                    .or_insert_with(|| format!("{relative}:{line_number}"));
            }
        }
    }
    out
}

/// Every `QUANTICK_*` inside a double-quoted literal on one line.
///
/// A name in a `//` comment is documentation, not a read, so the comment tail
/// is cut first. Quote counting is deliberately simple: the literals this
/// looks for are plain names with no escapes.
fn literal_hook_names(line: &str) -> BTreeSet<String> {
    let code = match line.find("//") {
        Some(at) if line[..at].matches('"').count().is_multiple_of(2) => &line[..at],
        _ => line,
    };
    let mut out = BTreeSet::new();
    let mut rest = code;
    while let Some(open) = rest.find('"') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('"') else { break };
        // `"QUANTICK_"` with nothing after it is the prefix the diagnostic
        // filters on, not the name of a hook.
        out.extend(
            hook_names(&after[..close])
                .into_iter()
                .filter(|name| name.len() > "QUANTICK_".len()),
        );
        rest = &after[close + 1..];
    }
    out
}

/// The `QUANTICK_*` names the application itself declares as not-a-hook.
///
/// Parsed out of `crates/ui-egui/src/hooks.rs`, where the startup diagnostic reads the table at
/// runtime: this crate cannot link the application, and a second copy could drift.
fn not_hooks(root: &Path) -> BTreeSet<String> {
    let Ok(source) = std::fs::read_to_string(root.join(HOOKS_MODULE)) else {
        return BTreeSet::new();
    };
    let Some(start) = source.find("const NOT_HOOKS:") else {
        return BTreeSet::new();
    };
    let table = match source[start..].find("];") {
        Some(end) => &source[start..start + end],
        None => &source[start..],
    };
    let mut out = BTreeSet::new();
    for line in table.lines() {
        for name in literal_hook_names(line) {
            out.insert(name);
        }
    }
    out
}

/// Every hook name a `declare_hooks!` or `MAIN_HOOKS` declaration carries,
/// with the `path:line` of the declaration.
fn declared_hooks(sources: &[(String, String)]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (relative, source) in sources {
        // A declaration may wrap across lines, so the scan runs over the whole
        // file and attributes each name to the line its literal sits on.
        let mut inside = false;
        for (index, line) in source.lines().enumerate() {
            // `hooks.rs` documents the macro with a worked example. A name in a doc comment is an
            // illustration, not a declaration.
            if line.trim_start().starts_with("///") || line.trim_start().starts_with("//!") {
                continue;
            }
            if line.contains("declare_hooks![") || line.contains("const MAIN_HOOKS") {
                inside = true;
            }
            if inside {
                for name in hook_names(line) {
                    out.entry(name)
                        .or_insert_with(|| format!("{relative}:{}", index + 1));
                }
                if line.contains("];") {
                    inside = false;
                }
            }
        }
    }
    out
}

/// Every `QUANTICK_*` named in a chunk of text.
fn hook_names(text: &str) -> BTreeSet<String> {
    let bytes = text.as_bytes();
    let mut out = BTreeSet::new();
    let mut index = 0;
    while let Some(offset) = text[index..].find("QUANTICK_") {
        let start = index + offset;
        let mut end = start;
        while end < bytes.len()
            && (bytes[end].is_ascii_uppercase()
                || bytes[end].is_ascii_digit()
                || bytes[end] == b'_')
        {
            end += 1;
        }
        out.insert(text[start..end].to_owned());
        index = end;
    }
    out
}

#[cfg(test)]
#[path = "generated_tests.rs"]
mod generated_tests;
