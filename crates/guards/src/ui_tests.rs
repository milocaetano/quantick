//! The UI crate's test code, rationed in total.
//!
//! An agent copies the shape it sees. `ui-egui` held 87,570 physical test
//! lines (81,794 as the total below counts them) when this guard was written,
//! mostly tests of behaviour that a
//! headless crate owns, driven through a whole app because the app is where
//! the precedent was. Every such test teaches the next session to write one
//! more, and nothing measured it: the [`size`] ban counts production lines
//! only and leaves test files out on purpose, and [`app_lines`] rations the
//! same production half. So this guard rations the other half.
//!
//! # What is counted
//!
//! The test lines of every `.rs` file under `crates/ui-egui/` (`target/`
//! excluded), by exactly the split [`size`] and [`app_lines`] already use, so
//! the two numbers partition the crate:
//!
//! - a file [`size::tracked`] rejects — `tests.rs`, `*_tests.rs`, anything
//!   under a `tests/` directory — is test code whole;
//! - any other file's test lines are its lines minus [`size::production_lines`],
//!   which are the column-0 `#[cfg(test)]` items: inline `mod` bodies, the
//!   `#[cfg(test)] #[path = ..] mod x;` declarations, test-only `fn`, `use`
//!   and `impl` blocks.
//!
//! A line is a line of [`str::lines`], as [`app_lines`] counts it. The
//! total leaves out the lines a split by behaviour has to add, so that moving
//! tests into more files never grows it: blank lines, `use` statements (every
//! line of a multi-line use tree), `mod x;` declarations, and the
//! `#[path = ..]` and `#[cfg(test)]` attribute lines that sit on them.
//! Comments still count. So the total is not literally the physical
//! complement of [`app_lines`]; the *set* of test lines it draws from is.
//!
//! # The ratchet
//!
//! **`ui-test-lines`** caps the counted sum, as the `crates/ui-egui` entry of
//! [`LINES_BASELINE`], the way [`app_lines`] caps the production half: over the
//! ceiling fails, more than [`SLACK`] below it asks for `--tighten`, which
//! writes a cut fragment for the branch and never raises anything. A pure
//! split leaves it unchanged or lower, because the header lines it adds to
//! each new file (`use super::*;`, a `mod` line) are not counted; new tests
//! are growth, paid by moving or deleting a ui-egui test the owner crate
//! already covers. The delta check in [`crate::delta`] holds a branch to
//! the same number against its merge base, so a signed fragment that lifts it
//! is flagged in CI like every other raise.

use std::fs;
use std::path::Path;

use crate::error::GuardError;
use crate::ratchet::{Baseline, Policy, Unmeasured};
use crate::{Finding, app_lines, size};

/// The recorded total and its budget.
pub const LINES_BASELINE: &str = crate::guard_manifest::MANIFEST_FILE;

/// The one entry of [`LINES_BASELINE`]: the UI crate.
pub const ENTRY: &str = "crates/ui-egui";

/// The tree measured. The trailing slash keeps a sibling such as a future
/// `crates/ui-egui-core` out of the count.
const SOURCE: &str = "crates/ui-egui/";

/// How far below a ceiling a measurement may sit before `--tighten` is asked
/// for: the [`app_lines`] number, for its reason.
pub const SLACK: usize = app_lines::SLACK;

/// What the guard asks for when the total grew.
pub const LINES_REMEDY: &str = "ui-egui's test code grew past its recorded ceiling. A test of \
    behaviour belongs in the headless crate that owns the behaviour (session, workspace, paper, \
    shell-runtime, ui-model, ...), where it needs no window: move it there, or delete a ui-egui \
    test the owner crate already covers, until the total is back under the ceiling. Splitting a \
    file by behaviour moves lines without removing any. A total that fell needs no argument: \
    `cargo run -p quantick-guards -- --tighten` writes the new number.";

/// What the guard asks for when a budget sits far above what it caps.
pub const BUDGET_SLACK_REMEDY: &str = "The recorded ceilings fell and the !budget has not caught \
    up. Nothing has to be argued: `cargo run -p quantick-guards -- --tighten` writes the new \
    total, and only ever downward.";

/// What the guard asks for when a baseline cannot be read as data.
pub const BASELINE_REMEDY: &str = "The ui-egui test baseline (the [ui-test-lines] section of \
    crates/guards/manifest.txt) could not be read as data, so no ceiling was \
    checked. Every line is blank, a `#` comment, the one `!budget <count>` directive, or \
    `<path> <count>`; the lines baseline holds the one `crates/ui-egui` entry. Fix the line the \
    finding names.";

/// What the guard asks for when the crate could not be measured whole.
pub const UNMEASURED_REMEDY: &str = "The test lines of crates/ui-egui could not be counted: a \
    path under it could not be listed, read or decoded. Fix the path the finding names. Until \
    then the guard is not reporting a clean tree; it is reporting that it could not look.";

/// The total's ratchet.
pub const LINES_POLICY: Policy = Policy {
    baseline_file: LINES_BASELINE,
    section: "ui-test-lines",
    // Zero: the one entry is always required.
    threshold: 0,
    slack: SLACK,
    // One entry, so the budget moves exactly when the entry does.
    budget_slack: SLACK,
    budget_headroom: 0,
    unit: "test lines",
    remedy: LINES_REMEDY,
    budget_remedy: LINES_REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// The counted test lines of one file at a workspace-relative path: of the
/// lines [`size::production_flags`] marks as not production, or every line of
/// a file [`size::tracked`] rejects, those that are not structural.
pub fn test_lines(relative: &str, source: &str) -> usize {
    let flags = if size::tracked(relative) {
        size::production_flags(source)
    } else {
        vec![false; source.lines().count()]
    };
    let mut counted = 0;
    let mut in_use = false;
    for (line, production) in source.lines().zip(flags) {
        let code = line.split("//").next().unwrap_or("").trim();
        let structural = if in_use || is_use(code) {
            in_use = !code.contains(';');
            true
        } else {
            line.trim().is_empty()
                || code == "#[cfg(test)]"
                || code.starts_with("#[path")
                || (unscoped(code).starts_with("mod ") && code.ends_with(';'))
        };
        if !production {
            counted += usize::from(!structural);
        }
    }
    counted
}

/// Whether a trimmed line opens a `use` statement, at any visibility.
fn is_use(code: &str) -> bool {
    unscoped(code).starts_with("use ")
}

/// A trimmed line without its leading `pub` or `pub(..)`.
fn unscoped(code: &str) -> &str {
    if let Some(rest) = code.strip_prefix("pub(") {
        return rest
            .split_once(')')
            .map_or(rest, |(_, item)| item.trim_start());
    }
    code.strip_prefix("pub ").map_or(code, str::trim_start)
}

/// Counted test lines of every `.rs` file under [`SOURCE`], sorted by path,
/// files with none included. An error naming everything the walk could not
/// measure, never a shorter list.
pub fn measure_lines(root: &Path) -> Result<Vec<(String, usize)>, Unmeasured> {
    let mut counts = Vec::new();
    let mut missed = Vec::new();
    let dir = root.join(SOURCE);
    if !dir.is_dir() {
        missed.push(format!("  {SOURCE}: not a readable directory"));
    } else {
        walk(&dir, root, &mut counts, &mut missed);
    }
    if !missed.is_empty() {
        return Err(Unmeasured { missed });
    }
    counts.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(counts)
}

fn walk(dir: &Path, root: &Path, counts: &mut Vec<(String, usize)>, missed: &mut Vec<String>) {
    let relative = |path: &Path| {
        path.strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            missed.push(format!(
                "  {}/: directory could not be listed: {e}",
                relative(dir)
            ));
            return;
        }
    };
    for entry in entries {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(e) => {
                missed.push(format!(
                    "  {}/: directory could not be listed: {e}",
                    relative(dir)
                ));
                continue;
            }
        };
        let name = relative(&path);
        if path.is_dir() {
            if path.file_name().and_then(|n| n.to_str()) != Some("target") {
                walk(&path, root, counts, missed);
            }
            continue;
        }
        if !name.ends_with(".rs") {
            continue;
        }
        match fs::read(&path).map(String::from_utf8) {
            Ok(Ok(source)) => {
                let lines = test_lines(&name, &source);
                counts.push((name, lines));
            }
            Ok(Err(_)) => missed.push(format!("  {name}: does not decode as UTF-8")),
            Err(e) => missed.push(format!("  {name}: could not be read: {e}")),
        }
    }
}

/// The rationed total: the counted test lines under [`SOURCE`].
pub fn measured(root: &Path) -> Result<usize, Unmeasured> {
    measure_lines(root).map(|files| files.iter().map(|(_, lines)| lines).sum())
}

/// The ratchet against the tree.
pub fn check(root: &Path) -> Vec<Finding> {
    let total = match measured(root) {
        Ok(total) => total,
        Err(unmeasured) => return vec![Finding::new(format!("  {unmeasured}"), UNMEASURED_REMEDY)],
    };
    match LINES_POLICY.baseline(root) {
        Ok(recorded) => lines_findings(&recorded, total),
        Err(problem) => vec![LINES_POLICY.unparsed(&problem)],
    }
}

fn lines_findings(recorded: &Baseline, total: usize) -> Vec<Finding> {
    if recorded.entry(ENTRY).is_none() {
        return vec![Finding::new(
            format!(
                "  {LINES_BASELINE}: no `{ENTRY}` entry — the measured total is {total}, and \
                 nothing caps it"
            ),
            BASELINE_REMEDY,
        )];
    }
    LINES_POLICY.against_one(recorded, ENTRY, total)
}

/// The edit-time question: a write to any `.rs` file under the crate, or to
/// the baseline or its fragments, asks the whole question.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let in_scope = (relative.starts_with(SOURCE)
        && relative.ends_with(".rs")
        && !relative.split('/').any(|part| part == "target"))
        || LINES_POLICY.owns(relative);
    if in_scope { check(root) } else { Vec::new() }
}

/// Lower the total's entry, and its budget, once the total has fallen more
/// than [`SLACK`] below. Refused when the crate could not be measured whole.
pub fn tighten_lines(root: &Path) -> Result<Vec<String>, GuardError> {
    LINES_POLICY.tighten_scalar(root, ENTRY, measured(root))
}

#[cfg(test)]
#[path = "ui_tests_tests.rs"]
mod ui_tests_tests;
