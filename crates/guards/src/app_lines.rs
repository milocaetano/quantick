//! The UI crate's absolute size, rationed.
//!
//! The number the refactor sprints were graded on was `ui-egui`'s *share* of the
//! workspace, `crate.lines.ui-egui_percent`. A share is a proxy that can be moved
//! without touching the trunk: it falls when any other crate grows, so a
//! branch that adds 5,000 lines to `chart` and none anywhere else reads as an
//! architectural improvement. The file-size ratchet cannot see it either —
//! splitting a file lowers every per-file number while the crate stays the
//! size it was.
//!
//! What the goal actually asks is that `ui-egui` stay a shell. So this guard caps
//! the absolute count: the production lines of every tracked file under
//! `crates/ui-egui/`, as [`size`] counts them, against the one `crates/ui-egui`
//! number in [`BASELINE_FILE`]. The number is written with room above the
//! crate, so an ordinary change passes and edits nothing here. Over it
//! fails, and the answer is to move code below the shell: no raise file is
//! read, and nothing asks for the number to follow the crate down.
//!
//! The measurement is the one `--report` prints as `crate.lines.ui-egui`, and a
//! test in `tests/guards.rs` holds the two equal, so the report and the
//! cap cannot drift into two definitions of "the size of `ui-egui`".
//!
//! A line that never names `egui` counts like any other, so UI-free code
//! piling up in `ui-egui` reaches the cap.

use std::path::Path;

use crate::Finding;
use crate::ratchet::{self, Policy, Unmeasured};
use crate::size;

/// The recorded cap.
pub const BASELINE_FILE: &str = crate::guard_manifest::MANIFEST_FILE;

/// The one baseline entry: the UI crate.
pub const ENTRY: &str = "crates/ui-egui";

/// The tree the total is taken over. The trailing slash keeps a sibling such
/// as a future `crates/ui-egui-core` out of the count.
const SOURCE: &str = "crates/ui-egui/";

/// What the guard asks for when the total is over the cap.
pub const REMEDY: &str = "crates/ui-egui is over its cap. The cap is not raised and takes no \
    raise file. Code that is not drawing belongs in a crate below `ui-egui`: move it there, in \
    this change or one before it. The files under crates/ui-egui/src that never name `egui` or \
    `eframe` are the first to go.";

/// What the guard asks for when the baseline itself cannot be read as data.
pub const BASELINE_REMEDY: &str = "The [app-lines] section of crates/guards/manifest.txt could not be read as \
    data, so no cap was checked. Every line is blank, a `#` comment or the one \
    `crates/ui-egui <count>`. Fix the line the finding names.";

/// What the guard asks for when the total could not be taken at all.
pub const UNMEASURED_REMEDY: &str = "The size of crates/ui-egui could not be taken, so no ceiling \
    was checked: a path under crates/ui-egui could not be listed, read or decoded. Fix the path the \
    finding names. Until then the guard is not reporting a clean tree; it is reporting that it \
    could not look.";

/// This guard's cap, read through the shared ceiling parser.
pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    section: "app-lines",
    // Zero: the one entry is always required, so a missing `crates/ui-egui` line
    // is a finding rather than a free pass.
    threshold: 0,
    // A cap takes no raise file and is never lowered by `--tighten`.
    raised: false,
    slack: 0,
    budget_slack: 0,
    budget_headroom: 0,
    unit: "production lines",
    remedy: REMEDY,
    budget_remedy: REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// The capped total today: production lines under [`SOURCE`]. An error
/// when the walk could not measure every path there, never a smaller number.
pub fn measured(root: &Path) -> Result<usize, Unmeasured> {
    size::measure_under(root, SOURCE).map(|counts| ratchet::total(&counts))
}

/// The total against the recorded cap.
pub fn check(root: &Path) -> Vec<Finding> {
    POLICY.check_scalar(root, ENTRY, measured(root), UNMEASURED_REMEDY)
}

/// The edit-time question. The quantity is a sum over the whole crate, so a
/// write to any tracked file under it — or to the baseline — asks the whole
/// question; anything else is out of scope.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let in_scope =
        (relative.starts_with(SOURCE) && size::tracked(relative)) || POLICY.owns(relative);
    if in_scope { check(root) } else { Vec::new() }
}

#[cfg(test)]
#[path = "app_lines_tests.rs"]
mod app_lines_tests;
