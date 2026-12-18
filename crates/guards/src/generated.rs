//! The guard that keeps the hook document and the code that reads hooks equal.
//!
//! The capability inventory and the UI behaviour and retry matrices are no
//! longer committed: `quantick-app --dump-*` renders them on demand from the
//! live registry, and the owners' tests check the properties they stated.
//!
//! # Hooks: one hand-written document, checked against the code
//!
//! `docs/ui-harness/hook-prose.md` is written by hand and nothing is generated
//! from it; this guard keeps its names and the `declare_hooks!` lists equal.
//! Hooks are checked in three directions, not two, and the third is the one
//! that matters: a `QUANTICK_*` the application **reads** must be declared.
//! Comparing declarations against prose alone left the worst case invisible —
//! a brand-new read declares nothing and is described nowhere, so both sets
//! agreed and the guard passed a hook that existed and could not be found.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::{Finding, workspace_root};

/// The hand-written hook document, one row per hook.
pub const PROSE_PATH: &str = "docs/ui-harness/hook-prose.md";

/// Scan the native capture sites, feed hooks and headless consumers of
/// captured scenario inputs. The application's registry covers all three.
const HOOK_SOURCE_DIRS: &[&str] = &[
    "crates/ui-egui/src",
    "crates/feed/src",
    "crates/ui-model/src",
];

/// Where the shared not-a-hook table is declared.
const HOOKS_MODULE: &str = "crates/ui-egui/src/hooks.rs";

/// Every violation across the repository.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    check_hooks(root, &mut findings);
    findings
}

/// Every violation this guard can attribute to one edited file.
///
/// The comparison is between a document and a directory of sources, so no
/// single file carries the answer. Rather than stay silent — the failure mode
/// this crate's own guards are written against — an edit to either side re-runs
/// the whole check, which costs a few milliseconds and reports the real state.
pub fn check_file(path: &Path, _contents: &str) -> Vec<Finding> {
    let relative = path.to_string_lossy().replace('\\', "/");
    let relevant =
        relative.ends_with(PROSE_PATH) || HOOK_SOURCE_DIRS.iter().any(|dir| relative.contains(dir));
    if !relevant {
        return Vec::new();
    }
    check(&workspace_root())
}

const REMEDY_HOOKS: &str = "Every `QUANTICK_*` the application reads owes a \
     `declare_hooks!` entry beside the read and a row in \
     docs/ui-harness/hook-prose.md, and nothing else may claim to be a hook. \
     Fix whichever half is wrong. A variable under the prefix that is genuinely not a launch hook goes on ALLOWLIST in \
     crates/guards/src/generated.rs, with the reason.";

/// The source reads, the declarations and the hand-written document must
/// name the same set.
///
/// This is the check that would have caught `QUANTICK_DRAWING_MANAGER`: a row
/// naming a variable nothing reads, which made a capture run look like a
/// broken surface rather than a typo.
fn check_hooks(root: &Path, findings: &mut Vec<Finding>) {
    let Ok(prose) = std::fs::read_to_string(root.join(PROSE_PATH)) else {
        findings.push(Finding::new(
            format!("{PROSE_PATH}: missing — the hook document is not there"),
            REMEDY_HOOKS,
        ));
        return;
    };

    let allowed = not_hooks(root);
    if allowed.is_empty() {
        findings.push(Finding::new(
            format!(
                "{HOOKS_MODULE}: the `NOT_HOOKS` table is missing or unreadable — the \n                 guard cannot tell a deliberate non-hook from an undeclared one"
            ),
            REMEDY_HOOKS,
        ));
    }
    let described: BTreeSet<String> = hook_names(&prose);
    let declared = declared_hooks(root);

    for (name, site) in &declared {
        if !described.contains(name) && !allowed.contains(name) {
            findings.push(Finding::new(
                format!(
                    "{site}: `{name}` is declared as a hook but {PROSE_PATH} never mentions it"
                ),
                REMEDY_HOOKS,
            ));
        }
    }
    // The direction that closes the loop. Without it a *new* read declares
    // nothing, is described nowhere, and both comparisons above stay silent —
    // which is precisely the hook that exists and cannot be found, the defect
    // this whole guard was written against.
    for (name, site) in read_hooks(root) {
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

    for name in &described {
        if !declared.contains_key(name) && !allowed.contains(name) {
            findings.push(Finding::new(
                format!(
                    "{PROSE_PATH}: `{name}` is described but no `declare_hooks!` in {} \
                     declares it — a capture setting it would reach nothing",
                    HOOK_SOURCE_DIRS.join(", ")
                ),
                REMEDY_HOOKS,
            ));
        }
    }
}

/// Every `QUANTICK_*` the shipped application names, with where it names it.
///
/// String literals in production code, which catches the two shapes a read
/// takes here: `env::var("QUANTICK_X")` directly, and the indirection through
/// a `const FOO_ENV: &str = "QUANTICK_X"` that several modules prefer. A name
/// appearing only in a comment is not a read and is not collected.
///
/// `#[cfg(test)] mod` blocks are skipped whole. Three variables live in them
/// and are not launch hooks; without this they would demand harness rows
/// describing hooks a release build never reads.
fn read_hooks(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut files = Vec::new();
    for dir in HOOK_SOURCE_DIRS {
        collect_rust_files(&root.join(dir), &mut files);
    }
    files.sort();
    for file in files {
        let Ok(source) = std::fs::read_to_string(&file) else {
            continue;
        };
        let relative = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        if is_test_source(&relative) {
            continue;
        }
        for (line_number, line) in production_lines(&source) {
            for name in literal_hook_names(line) {
                out.entry(name)
                    .or_insert_with(|| format!("{relative}:{line_number}"));
            }
        }
    }
    out
}

/// The lines of a source file that a release build compiles, numbered from 1.
///
/// Brace-counted rather than parsed: a `#[cfg(test)]` attribute opens a region
/// that ends when the braces it opened close again. Crude, and right for the
/// shape this repository actually writes — one `#[cfg(test)] mod tests` per
/// file, at the end.
fn production_lines(source: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut depth: i32 = 0;
    let mut skipping = false;
    let mut opened = false;
    for (index, line) in source.lines().enumerate() {
        if !skipping && line.trim_start().starts_with("#[cfg(test)]") {
            skipping = true;
            opened = false;
            depth = 0;
            continue;
        }
        if skipping {
            depth += line.matches('{').count() as i32;
            depth -= line.matches('}').count() as i32;
            if line.contains('{') {
                opened = true;
            }
            // A braced item ends when its braces balance. A brace-less one --
            // `#[cfg(test)] mod tests;`, `#[cfg(test)] use ...;` -- ends at its
            // own semicolon, and treating it as if it opened a block would
            // swallow the whole rest of the file, which is how a read below it
            // would escape the scan entirely.
            if (opened && depth <= 0) || (!opened && line.trim_end().ends_with(';')) {
                skipping = false;
            }
            continue;
        }
        out.push((index + 1, line));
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
/// Parsed out of `crates/ui-egui/src/hooks.rs` rather than copied here. The table
/// is read at runtime by the startup diagnostic, so it has to live in the
/// application; this crate has no dependencies and cannot link it, and a
/// second copy kept in step by hand is the failure this guard exists to catch.
/// `crates/guards/tests/session_gap_agreement.rs` is the same pattern.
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

/// Whether a source file holds tests rather than shipped code.
///
/// `crates/ui-egui` keeps whole modules of tests in `src/**/tests/`, in `tests.rs`
/// files and in files suffixed `_tests.rs`, none of which a release build
/// compiles. A `QUANTICK_*` named in one is a fixture, not a hook, and
/// demanding a harness row for it would document something that does not
/// exist.
fn is_test_source(relative: &str) -> bool {
    relative.contains("/tests/")
        || relative.ends_with("/tests.rs")
        || relative.ends_with("_tests.rs")
}

/// Every hook name a `declare_hooks!` or `MAIN_HOOKS` declaration carries,
/// with the `path:line` of the declaration.
fn declared_hooks(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut files = Vec::new();
    for dir in HOOK_SOURCE_DIRS {
        collect_rust_files(&root.join(dir), &mut files);
    }
    files.sort();
    for file in files {
        let Ok(source) = std::fs::read_to_string(&file) else {
            continue;
        };
        let relative = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        // A declaration may wrap across lines, so the scan runs over the whole
        // file and attributes each name to the line its literal sits on.
        let mut inside = false;
        for (index, line) in source.lines().enumerate() {
            // `hooks.rs` documents the macro with a worked example. A name in a
            // doc comment is an illustration, not a declaration, and counting
            // it would let a prose row for a hook nothing declares pass.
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

fn collect_rust_files(directory: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rust_files(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

#[cfg(test)]
#[path = "generated_tests.rs"]
mod generated_tests;
