//! The UI crate's absolute size, capped, so `ui-egui` stays a shell.
//!
//! One scan of every `.rs` file under `crates/ui-egui/` (`target/` excluded) splits its lines as
//! [`size`] does and holds each half under its own cap in the manifest:
//!
//! - **production**: every line of a file [`size::tracked`] accepts, outside its column-0
//!   `#[cfg(test)]` items. A line that never names `egui` counts like any other.
//! - **tests**: every other line, less those a split by behaviour has to add, so that moving tests
//!   into more files never grows it: blank lines, `use` statements (every line of a multi-line use
//!   tree), `mod x;` declarations, and `#[path = ..]` and `#[cfg(test)]` attribute lines. Comments
//!   still count.
//!
//! The totals are absolute, not a share of the workspace, which would fall whenever another crate
//! grew, and cover the whole crate, because splitting a file moves nothing out.
//!
//! Each number is written with room above the crate, so an ordinary change passes and edits nothing
//! here. Over it fails, and the answer is to move code or tests below the shell; nothing asks for
//! the number to follow the crate down.
//!
//! The production total is the one `--report` prints as `crate.lines.ui-egui`; a test in
//! `tests/guards.rs` holds the two equal.

use std::fs;
use std::path::Path;

use crate::caps::Policy;
use crate::error::Unmeasured;
use crate::walk::{self, Links, Missed};
use crate::{Finding, size};

/// The cap on production lines.
pub const PRODUCTION: &str = "crates/ui-egui production";

/// The cap on test lines.
pub const TESTS: &str = "crates/ui-egui tests";

/// The tree both totals are taken over.
const SOURCE: &str = "crates/ui-egui";

/// What the guard asks for when a total is over its cap.
pub const REMEDY: &str = "crates/ui-egui is over a cap, and only the owner's explicit request raises them. Over \
    `production`: code that is not drawing belongs in a crate below `ui-egui`; move it there, in \
    this change or one before it, starting with the files under crates/ui-egui/src that never name \
    `egui` or `eframe`. Over `tests`: a test of behaviour belongs in the headless crate that owns \
    the behaviour (session, workspace, paper, shell-runtime, ui-model, ...), where it needs no \
    window; move it there, or delete a ui-egui test the owner crate already covers. Splitting a \
    file moves lines without removing any.";

/// What the guard asks for when the section cannot be read as data.
pub const SECTION_REMEDY: &str = "The [app-lines] section of crates/guards/manifest.txt does not \
    hold the two caps `crates/ui-egui production <count>` and `crates/ui-egui tests <count>`. \
    Every other line is blank or a `#` comment. Fix the line the finding names.";

/// What the guard asks for when the totals could not be taken at all.
pub const UNMEASURED_REMEDY: &str = "The size of crates/ui-egui could not be taken, so no cap \
    was checked: a path under crates/ui-egui could not be listed, read or decoded. Fix the path the \
    finding names. Until then the guard is not reporting a clean tree; it is reporting that it \
    could not look.";

/// This guard's caps, read through the shared parser.
pub const POLICY: Policy = Policy {
    section: "app-lines",
    unit: "lines",
    remedy: REMEDY,
    section_remedy: SECTION_REMEDY,
};

/// The production and the counted test lines of one file at a workspace-relative path.
pub fn split(relative: &str, source: &str) -> (usize, usize) {
    let flags = if size::tracked(relative) {
        size::production_flags(source)
    } else {
        vec![false; source.lines().count()]
    };
    let (mut production, mut tests) = (0, 0);
    let mut in_use = false;
    for (line, ships) in source.lines().zip(flags) {
        let code = line.split("//").next().unwrap_or("").trim();
        let structural = if in_use || unscoped(code).starts_with("use ") {
            in_use = !code.contains(';');
            true
        } else {
            line.trim().is_empty()
                || code == "#[cfg(test)]"
                || code.starts_with("#[path")
                || (unscoped(code).starts_with("mod ") && code.ends_with(';'))
        };
        production += usize::from(ships);
        tests += usize::from(!ships && !structural);
    }
    (production, tests)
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

/// Both totals today, under the names of their caps. An error naming everything
/// the walk could not measure, never a smaller number.
pub fn measured(root: &Path) -> Result<[(String, usize); 2], Unmeasured> {
    if !root.join(SOURCE).is_dir() {
        return Err(Unmeasured {
            missed: vec![format!("  {SOURCE}/: not a readable directory")],
        });
    }
    let listing = walk::files(
        root,
        SOURCE,
        Links::Follow,
        &walk::outside_target,
        &|path| path.ends_with(".rs"),
    );
    let mut missed: Vec<String> = listing.missed.iter().map(Missed::line).collect();
    let (mut production, mut tests) = (0, 0);
    for name in listing.files {
        match fs::read(root.join(&name)).map(String::from_utf8) {
            Ok(Ok(source)) => {
                let file = split(&name, &source);
                production += file.0;
                tests += file.1;
            }
            Ok(Err(_)) => missed.push(format!("  {name}: does not decode as UTF-8")),
            Err(e) => missed.push(Missed::unread(&name, &e).line()),
        }
    }
    if !missed.is_empty() {
        return Err(Unmeasured { missed });
    }
    Ok([
        (PRODUCTION.to_owned(), production),
        (TESTS.to_owned(), tests),
    ])
}

/// Both totals against their recorded caps; a cap that is not recorded is a finding.
pub fn check(root: &Path) -> Vec<Finding> {
    let totals = match measured(root) {
        Ok(totals) => totals,
        Err(unmeasured) => {
            return vec![Finding::new(format!("  {unmeasured}"), UNMEASURED_REMEDY)];
        }
    };
    let caps = match POLICY.read(root) {
        Ok(caps) => caps,
        Err(problem) => return vec![POLICY.unread(&problem)],
    };
    let (recorded, missing): (Vec<_>, Vec<_>) = totals
        .into_iter()
        .partition(|(name, _)| caps.iter().any(|cap| cap.name == *name));
    let mut findings = POLICY.against(&caps, &recorded);
    findings.extend(missing.iter().map(|(name, total)| {
        let line = format!(
            "  {name}: {total} lines, and no cap in [{}]",
            POLICY.section
        );
        Finding::new(line, SECTION_REMEDY)
    }));
    findings
}

#[cfg(test)]
#[path = "app_lines_tests.rs"]
mod app_lines_tests;
