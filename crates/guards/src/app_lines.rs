//! The UI crate's absolute size, capped, so `ui-egui` stays a shell.
//!
//! The count is the production lines of every tracked file under `crates/ui-egui/`, as [`size`]
//! counts them, against the one `crates/ui-egui` number in the manifest. It is absolute, not a
//! share of the workspace, which would fall whenever another crate grew, and it covers the whole
//! crate, because splitting a file lowers every per-file number and moves nothing out. A line that
//! never names `egui` counts like any other.
//!
//! The number is written with room above the crate, so an ordinary change passes and edits nothing
//! here. Over it fails, and the answer is to move code below the shell;
//! nothing asks for the number to follow the crate down.
//!
//! The measurement is the one `--report` prints as `crate.lines.ui-egui`; a test in
//! `tests/guards.rs` holds the two equal.

use std::path::Path;

use crate::Finding;
use crate::caps::Policy;
use crate::error::Unmeasured;
use crate::size;

/// The one baseline entry: the UI crate.
pub const ENTRY: &str = "crates/ui-egui";

/// The tree the total is taken over. The trailing slash keeps a sibling such
/// as a future `crates/ui-egui-core` out of the count.
const SOURCE: &str = "crates/ui-egui/";

/// What the guard asks for when the total is over the cap.
pub const REMEDY: &str = "crates/ui-egui is over its cap. The cap is not raised. Code that is \
    not drawing belongs in a crate below `ui-egui`: move it there, in this change or one before it. The files under crates/ui-egui/src that never name `egui` or \
    `eframe` are the first to go.";

/// What the guard asks for when the section cannot be read as data.
pub const SECTION_REMEDY: &str = "The [app-lines] section of crates/guards/manifest.txt could not be read as \
    data, so no cap was checked. Every line is blank, a `#` comment or the one \
    `crates/ui-egui <count>`. Fix the line the finding names.";

/// What the guard asks for when the total could not be taken at all.
pub const UNMEASURED_REMEDY: &str = "The size of crates/ui-egui could not be taken, so no cap \
    was checked: a path under crates/ui-egui could not be listed, read or decoded. Fix the path the \
    finding names. Until then the guard is not reporting a clean tree; it is reporting that it \
    could not look.";

/// This guard's cap, read through the shared ceiling parser.
pub const POLICY: Policy = Policy {
    section: "app-lines",
    unit: "production lines",
    remedy: REMEDY,
    section_remedy: SECTION_REMEDY,
};

/// The capped total today: production lines under `SOURCE`. An error
/// when the walk could not measure every path there, never a smaller number.
pub fn measured(root: &Path) -> Result<usize, Unmeasured> {
    size::measure_under(root, SOURCE).map(|counts| counts.iter().map(|(_, lines)| lines).sum())
}

/// The total against the recorded cap.
pub fn check(root: &Path) -> Vec<Finding> {
    POLICY.check_one(root, ENTRY, measured(root), UNMEASURED_REMEDY)
}

#[cfg(test)]
#[path = "app_lines_tests.rs"]
mod app_lines_tests;
