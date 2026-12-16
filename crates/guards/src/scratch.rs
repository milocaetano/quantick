//! Grep guard for temporary directories nobody owns.
//!
//! A test that spells `std::env::temp_dir()` itself names the folder after a process id, which the OS reuses, so a later run can inherit an earlier run's files; and it removes nothing, leaking entries into `%TEMP%`.
//!
//! Neither is visible to fmt, clippy, build or the suite, so the rule is mechanical: **only a crate's own scratch module may ask for the temporary directory**. Those modules carry a run token no other run can reproduce plus a `Drop` that removes the tree.
//!
//! # What this cannot see
//!
//! It reads text, not types: a helper that returns a path from an allowed module and never removes it passes. The guard makes the one place that mints temporary paths explicit and reviewable.

use std::fs;
use std::path::Path;

use crate::Finding;

/// What a test-side path has to go through: modules that mint scratch paths that remove themselves. `crates/test-support/src/scratch.rs` is the shared copy; `guards` keeps its own because it has no dependencies.
const SCRATCH_MODULES: &[&str] = &[
    "crates/guards/src/scratch_dir.rs",
    "crates/test-support/src/scratch.rs",
];

/// Files outside a scratch module that may still read the temporary directory. Empty; an entry needs a reason beside it.
const ALLOWED: &[&str] = &[];

/// The call this guard hunts for: the bare `temp_dir` call, so `use std::env::temp_dir;` and `std::env :: temp_dir()` are caught too.
///
/// Written split so the guard's own source does not match it.
const NEEDLE: &str = concat!("temp_", "dir(");

fn scan(dir: &Path, root: &Path, violations: &mut Vec<String>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        // Reported, not skipped: a permission error or a locked tree must not give a green verdict.
        Err(e) => {
            let relative = relative_to(dir, root);
            violations.push(format!("{relative}/: directory could not be listed: {e}"));
            return;
        }
    };
    for entry in entries {
        // Reported, not panicked on: one IO error must not abort the scan as a crash.
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(e) => {
                let relative = relative_to(dir, root);
                violations.push(format!("{relative}/: an entry could not be read: {e}"));
                continue;
            }
        };
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            scan(&path, root, violations);
            continue;
        }
        let relative = relative_to(&path, root);
        if !in_scope(&relative) {
            continue;
        }
        inspect(&path, &relative, violations);
    }
}

/// A workspace-relative path with forward slashes, so a finding reads the same on either platform.
fn relative_to(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Whether a workspace-relative path is one this guard reads; the single owner of that question, shared with [`check_file`].
fn in_scope(relative: &str) -> bool {
    relative.starts_with("crates/")
        && relative.ends_with(".rs")
        && !relative.split('/').any(|part| part == "target")
        && !SCRATCH_MODULES.contains(&relative)
        && !ALLOWED.contains(&relative)
}

/// The per-file half of the scan, shared with [`check_file`].
fn inspect(path: &Path, relative: &str, violations: &mut Vec<String>) {
    // A file that will not read is reported rather than skipped, so `check_file` never answers "clean" for sources nobody opened.
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            violations.push(format!("{relative}: could not be read: {e}"));
            return;
        }
    };
    for (line_no, line) in text.lines().enumerate() {
        // Line comments are prose and skipped. A `/* ... */` block is not tracked, as that would need a parser; reword the line if one ever trips the finding.
        if line.trim_start().starts_with("//") {
            continue;
        }
        if line.contains(NEEDLE) {
            violations.push(format!(
                "{relative}:{}: asks for the temporary directory directly",
                line_no + 1,
            ));
        }
    }
}

/// What the guard asks for beyond the list of violations.
pub const REMEDY: &str = "A temporary path was minted outside its crate's scratch module. Take it \
                          from that module instead — `ScratchDir`/`ScratchFile` where a test can \
                          hold the value, `thread_dir` where the path is handed to something the \
                          test does not own — so it carries a run token and is removed.";

/// Every unowned temporary path found under `crates`.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut violations = Vec::new();
    scan(&root.join("crates"), root, &mut violations);
    // One class of violation, one remedy.
    violations
        .into_iter()
        .map(|v| Finding::new(v, REMEDY))
        .collect()
}

/// The same check for one file. A path outside `crates/`, a scratch module,
/// or a non-Rust file reports nothing.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !in_scope(relative) {
        return Vec::new();
    }
    let mut violations = Vec::new();
    inspect(&root.join(relative), relative, &mut violations);
    violations
        .into_iter()
        .map(|v| Finding::new(v, REMEDY))
        .collect()
}

#[cfg(test)]
#[path = "scratch_tests.rs"]
mod scratch_tests;
