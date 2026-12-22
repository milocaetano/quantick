//! Grep guard for temporary directories nobody owns.
//!
//! A test that spells `std::env::temp_dir()` itself gets two things wrong that
//! nothing else in the build can see.
//!
//! It names the folder after `std::process::id()`, because that is the only
//! unique-looking number `std` offers for free. A process id is *reused* —
//! Windows hands one back within minutes — so the folder a later run creates
//! is the folder an earlier run left behind, and the test asserts on the
//! previous run's files. The failure looks exactly like the change under
//! test. Three `paper_trading` tests failed that way, and the same shape has
//! taken app tests down in CI on `main`.
//!
//! And it removes nothing. `%TEMP%` on the host that runs this suite daily
//! held 450,227 `quantick-*` entries on 2026-09-04.
//!
//! Neither is visible to fmt, clippy, build or the suite: the leak is silent
//! by construction, and the collision only fires when the operating system
//! happens to reuse a number. So the rule is mechanical instead — **only a
//! crate's own scratch module may ask for the temporary directory**, and
//! those modules carry a run token no other run can reproduce plus a `Drop`
//! that removes the tree.
//!
//! # What this cannot see
//!
//! It reads text, not types: a helper that returns a path from an allowed
//! module and never removes it passes. The guard makes the *one* place where
//! temporary paths are minted explicit and reviewable, which is what makes
//! the removal reviewable too — not a proof that every test cleans up.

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

/// Files outside a scratch module that may still read the temporary
/// directory. Empty, and meant to stay that way: an entry here is a place the
/// rule does not reach, so each one needs a reason beside it saying why the
/// path it mints cannot leak and when the entry goes.
const ALLOWED: &[&str] = &[];

/// The call this guard hunts for.
///
/// The bare call rather than `env::temp_dir()`, because the qualified spelling
/// is only one of the ways to write it: `use std::env::temp_dir;` and a bare
/// `temp_dir()`, or `std::env :: temp_dir()`, are the same call and were both
/// invisible to a needle that insisted on the path. Matching the call itself
/// costs one rule — no source outside a scratch module may name a function
/// called `temp_dir` — which is why `chart_layers`'s local helper of that name
/// was renamed rather than exempted.
///
/// Written split so the guard's own source does not match it; the file would
/// otherwise be its own first finding.
const NEEDLE: &str = concat!("temp_", "dir(");

/// Whether a workspace-relative path is one this guard reads. The single
/// owner of that question, called by the walker and by [`check_file`], so the
/// whole-repo run and the edit-time hook can never disagree about scope.
fn in_scope(relative: &str) -> bool {
    relative.starts_with("crates/")
        && relative.ends_with(".rs")
        && !relative.split('/').any(|part| part == "target")
        && !SCRATCH_MODULES.contains(&relative)
        && !ALLOWED.contains(&relative)
}

/// The per-file half of the scan, shared with [`check_file`].
fn inspect(root: &Path, relative: &str) -> Vec<Finding> {
    // A file that will not read is reported rather than skipped. Silence here
    // would make `check_file` answer "clean" for a file the scan could not
    // read, which breaks the one property the hook and the scan must share —
    // and a guard that goes quiet over sources nobody opened is the failure
    // this whole family exists to make impossible.
    let text = match fs::read_to_string(root.join(relative)) {
        Ok(text) => text,
        Err(e) => return vec![Missed::unread(relative, &e).finding()],
    };
    let mut findings = Vec::new();
    for (line_no, line) in text.lines().enumerate() {
        // A line comment is prose, and this guard's own documentation names
        // the call it hunts for. A commented-out call leaks nothing either.
        //
        // Line comments only: a `temp_dir(` inside a `/* … */` block would
        // still be a finding. That is a false positive on paper and none in
        // practice — this workspace's Rust holds four block comments in
        // total, none of them near a temporary path — and the alternative is
        // tracking comment state across lines, which is a parser, in the
        // crate that is allowed no dependencies. If one ever appears, the
        // finding says which line and the fix is to reword it.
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
