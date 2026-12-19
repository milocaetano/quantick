//! The UI crate's absolute size, rationed.
//!
//! The number the refactor sprints were graded on was `ui-egui`'s *share* of the
//! workspace, `crate.lines.ui-egui_percent`. A share is a proxy that can be moved
//! without touching the trunk: it falls when any other crate grows, so a
//! branch that adds 5,000 lines to `pine` and none anywhere else reads as an
//! architectural improvement. The file-size ratchet cannot see it either —
//! splitting a file lowers every per-file number while the crate stays the
//! size it was.
//!
//! What the goal actually asks is that `ui-egui` get smaller. So this guard caps
//! the absolute count: the production lines of every tracked file under
//! `crates/ui-egui/`, as [`size`] counts them, recorded once as the `crates/ui-egui`
//! entry of [`BASELINE_FILE`] on the shared [`Policy`]. Over the ceiling
//! fails; more than [`SLACK`] below it asks for `--tighten`; a raise is a
//! signed fragment a reviewer can argue with.
//!
//! The measurement is the one `--report` prints as `crate.lines.ui-egui`, and a
//! test in `tests/guards.rs` holds the two rows equal, so the report and the
//! ratchet cannot drift into two definitions of "the size of `ui-egui`".

use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::ratchet::{self, Policy, Unmeasured};
use crate::size;

/// The recorded ceiling and its budget.
pub const BASELINE_FILE: &str = crate::guard_manifest::MANIFEST_FILE;

/// The one baseline entry: the UI crate.
pub const ENTRY: &str = "crates/ui-egui";

/// The tree the total is taken over. The trailing slash keeps a sibling such
/// as a future `crates/ui-egui-core` out of the count.
const SOURCE: &str = "crates/ui-egui/";

/// How far below its ceiling the total may sit before the entry must be
/// tightened: the UI-free ratchet's number, for its reason.
pub const SLACK: usize = crate::ui_free::SLACK;

/// What the guard asks for when the total is over, or far under, its ceiling.
pub const REMEDY: &str = "Over the ceiling, the UI crate grew. New code that is not drawing \
    belongs in a crate below `ui-egui`; code that is drawing docks as a new file against an existing \
    port, and pays for itself by moving as many lines out of crates/ui-egui in the same change. A \
    deliberate raise is a new file at crates/guards/raises/app-lines--<branch>.txt, \
    `crates/ui-egui +N` with a comment saying why, never an edit to the baseline \
    every open branch would conflict on. A total that fell needs no argument: `cargo run -p quantick-guards -- --tighten` \
    writes the new number.";

/// What the guard asks for when the budget has fallen far below its entry.
pub const BUDGET_SLACK_REMEDY: &str = "The recorded ceiling fell and the !budget has not caught \
    up. Nothing has to be argued: `cargo run -p quantick-guards -- --tighten` writes the new \
    total, and only ever downward.";

/// What the guard asks for when the baseline itself cannot be read as data.
pub const BASELINE_REMEDY: &str = "The [app-lines] section of crates/guards/manifest.txt could not be read as \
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
    section: "app-lines",
    // Zero: the one entry is always required, so a missing `crates/ui-egui` line
    // is a finding rather than a free pass.
    threshold: 0,
    slack: SLACK,
    // One entry, so the budget moves exactly when the entry does.
    budget_slack: SLACK,
    // Zero: the budget sums signed permissions, and a raise is an act.
    budget_headroom: 0,
    unit: "production lines",
    remedy: REMEDY,
    budget_remedy: REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// The rationed total today: production lines under [`SOURCE`]. An error
/// when the walk could not measure every path there, never a smaller number.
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

/// The edit-time question. The quantity is a sum over the whole crate, so a
/// write to any tracked file under it — or to the baseline — asks the whole
/// question; anything else is out of scope.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let in_scope =
        (relative.starts_with(SOURCE) && size::tracked(relative)) || POLICY.owns(relative);
    if in_scope { check(root) } else { Vec::new() }
}

/// Lower the entry, and the budget with it, once the total has fallen more
/// than [`SLACK`] below. Refused when the crate could not be measured whole.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    let total =
        measured(root).map_err(|unmeasured| GuardError::unmeasured("app-lines", unmeasured))?;
    POLICY.tighten(root, &[(ENTRY.to_owned(), total)], 0)
}

#[cfg(test)]
#[path = "app_lines_tests.rs"]
mod app_lines_tests;
