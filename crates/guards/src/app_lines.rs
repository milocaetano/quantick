//! The UI crate's absolute size, rationed.
//!
//! A share of the workspace can be moved without touching the trunk, so this guard caps the absolute count: the production lines of every tracked file under `crates/ui-egui/`, as [`size`] counts them, recorded as the `crates/ui-egui` entry of [`BASELINE_FILE`] on the shared [`Policy`]. Over the ceiling fails; more than [`SLACK`] below it asks for `--tighten`; a raise is two signed edits a reviewer can argue with.
//!
//! The measurement is the one `--report` prints as `crate.lines.ui-egui`; a test in `tests/guards.rs` holds the two equal.

use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::ratchet::{self, Policy, Unmeasured};
use crate::size;

/// The recorded ceiling and its budget.
pub const BASELINE_FILE: &str = "crates/guards/app-lines-baseline.txt";

/// The one baseline entry: the UI crate.
pub const ENTRY: &str = "crates/ui-egui";

/// The tree the total is taken over; the trailing slash keeps a sibling crate out.
const SOURCE: &str = "crates/ui-egui/";

/// How far below its ceiling the total may sit before the entry must be tightened.
pub const SLACK: usize = size::SLACK;

/// What the guard asks for when the total is over, or far under, its ceiling.
pub const REMEDY: &str = "Over the ceiling, the UI crate grew. New code that is not drawing \
    belongs in a crate below `ui-egui`; code that is drawing docks as a new file against an existing \
    port, and pays for itself by moving as many lines out of crates/ui-egui in the same change. A \
    deliberate raise is a new file in crates/guards/app-lines-baseline.d/ named for the branch, \
    `crates/ui-egui +N` and `!budget +N` with a comment saying why, never an edit to the baseline \
    every open branch would conflict on. A total that fell needs no argument: `cargo run -p quantick-guards -- --tighten` \
    writes the new number.";

/// What the guard asks for when the budget has fallen far below its entry.
pub const BUDGET_SLACK_REMEDY: &str = "The recorded ceiling fell and the !budget has not caught \
    up. Nothing has to be argued: `cargo run -p quantick-guards -- --tighten` writes the new \
    total, and only ever downward.";

/// What the guard asks for when the baseline itself cannot be read as data.
pub const BASELINE_REMEDY: &str = "crates/guards/app-lines-baseline.txt could not be read as \
    data, so no ceiling was checked. Every line is blank, a `#` comment, the one \
    `!budget <count>` directive, or `crates/ui-egui <count>`. Fix the line the finding names.";

/// What the guard asks for when the total could not be taken at all.
pub const UNMEASURED_REMEDY: &str = "The size of crates/ui-egui could not be taken, so no ceiling \
    was checked: a path under crates/ui-egui could not be listed, read or decoded. Fix the path the \
    finding names. Until then the guard is not reporting a clean tree; it is reporting that it \
    could not look.";

/// This guard's ratchet: the shared mechanism, with this guard's wording.
pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    threshold: 0,
    slack: SLACK,
    budget_slack: SLACK,
    budget_headroom: 0,
    unit: "production lines",
    remedy: REMEDY,
    budget_remedy: REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// The rationed total: production lines under `SOURCE`; an error, never a smaller number, when a path could not be measured.
pub fn measured(root: &Path) -> Result<usize, Unmeasured> {
    size::measure_under(root, SOURCE).map(|counts| ratchet::total(&counts))
}

/// The total against the recorded ceiling and its budget.
pub fn check(root: &Path) -> Vec<Finding> {
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    match measured(root) {
        Ok(total) => POLICY.against(&recorded, &[(ENTRY.to_owned(), total)], 0, &|path| {
            path == ENTRY
        }),
        Err(unmeasured) => vec![Finding::new(format!("  {unmeasured}"), UNMEASURED_REMEDY)],
    }
}

/// The edit-time question: a write to any tracked file under the crate, or to the baseline, asks the whole question.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let in_scope =
        (relative.starts_with(SOURCE) && size::tracked(relative)) || POLICY.owns(relative);
    if in_scope { check(root) } else { Vec::new() }
}

/// Lower the entry and the budget once the total has fallen more than [`SLACK`] below; refused when the crate could not be measured whole.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    let total =
        measured(root).map_err(|unmeasured| GuardError::unmeasured("app-lines", unmeasured))?;
    POLICY.tighten(root, &[(ENTRY.to_owned(), total)], 0)
}

#[cfg(test)]
#[path = "app_lines_tests.rs"]
mod app_lines_tests;
