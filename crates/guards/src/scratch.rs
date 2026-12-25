//! Grep guard for temporary directories nobody owns.
//!
//! **Only a crate's own scratch module may ask for the temporary directory.** Those modules carry a
//! run token no other run can reproduce plus a `Drop` that removes the tree. A test that spells
//! `std::env::temp_dir()` itself names the folder after `std::process::id()`, which the operating
//! system reuses, so it can assert on an earlier run's files; and it removes nothing.
//!
//! # What this cannot see
//!
//! It reads text, not types: a helper that returns a path from an allowed module and never removes
//! it passes. The guard makes the *one* place where temporary paths are minted explicit and
//! reviewable; it is not a proof that every test cleans up.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::walk::{self, Links, Missed};

/// What a test-side path has to go through: modules whose whole job is
/// minting scratch paths that remove themselves.
/// `crates/test-support/src/scratch.rs` is the shared copy, which every other
/// crate's tests reach through a `quantick-test-support` dev-dependency.
/// `guards` keeps its own because it depends on nothing at all.
const SCRATCH_MODULES: &[&str] = &[
    "crates/guards/src/scratch_dir.rs",
    "crates/test-support/src/scratch.rs",
];

/// Files outside a scratch module that may still read the temporary directory. Empty, and meant to
/// stay that way: an entry needs a reason beside it saying why the path it mints cannot leak and
/// when the entry goes.
const ALLOWED: &[&str] = &[];

/// The call this guard hunts for. The bare call rather than `env::temp_dir()`, so `use
/// std::env::temp_dir;` with a bare `temp_dir()`, or `std::env :: temp_dir()`, is caught too. The
/// cost is one rule: no source outside a scratch module may name a function called `temp_dir`.
///
/// Written split so the guard's own source does not match it.
const NEEDLE: &str = concat!("temp_", "dir(");

/// Whether a workspace-relative path is one this guard reads. The single owner of that question,
/// called by the walker and by [`check_file`], so the two cannot disagree about scope.
fn in_scope(relative: &str) -> bool {
    relative.starts_with("crates/")
        && relative.ends_with(".rs")
        && !relative.split('/').any(|part| part == "target")
        && !SCRATCH_MODULES.contains(&relative)
        && !ALLOWED.contains(&relative)
}

/// The per-file half of the scan, shared with [`check_file`].
fn inspect(root: &Path, relative: &str) -> Vec<Finding> {
    // A file that will not read is reported rather than skipped: silence would answer "clean" for a
    // file nobody opened.
    let text = match fs::read_to_string(root.join(relative)) {
        Ok(text) => text,
        Err(e) => return vec![Missed::unread(relative, &e).finding()],
    };
    let mut findings = Vec::new();
    for (line_no, line) in text.lines().enumerate() {
        // A line comment is prose, and a commented-out call leaks nothing. Line comments only: a
        // `temp_dir(` inside a `/* … */` block is still a finding, which over-reports; reword it.
        if line.trim_start().starts_with("//") {
            continue;
        }
        if line.contains(NEEDLE) {
            findings.push(Finding::new(
                format!(
                    "{relative}:{}: asks for the temporary directory directly",
                    line_no + 1,
                ),
                REMEDY,
            ));
        }
    }
    findings
}

/// What the guard asks for beyond the list of violations.
pub const REMEDY: &str = "A temporary path was minted outside its crate's scratch module. Take it \
                          from that module instead — `ScratchDir`/`ScratchFile` where a test can \
                          hold the value, `thread_dir` where the path is handed to something the \
                          test does not own — so it carries a run token and is removed.";

/// Every unowned temporary path found under `crates`.
pub fn check(root: &Path) -> Vec<Finding> {
    let listing = walk::files(
        root,
        "crates",
        Links::Follow,
        &walk::outside_target,
        &in_scope,
    );
    let mut findings: Vec<Finding> = listing.missed.iter().map(Missed::finding).collect();
    for relative in &listing.files {
        findings.extend(inspect(root, relative));
    }
    findings
}

/// The same check for one file. A path outside `crates/`, a scratch module,
/// or a non-Rust file reports nothing.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !in_scope(relative) {
        return Vec::new();
    }
    inspect(root, relative)
}

#[cfg(test)]
#[path = "scratch_tests.rs"]
mod scratch_tests;
