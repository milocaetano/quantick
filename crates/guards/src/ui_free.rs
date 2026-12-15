//! UI-free code in the UI crate, rationed.
//!
//! `ui-egui` is the only crate that may know the UI library and the only one the [`headless`] guard does not scan, so UI-free code could accumulate there unchecked. This guard caps it: the quantity is the production lines `crates/ui-egui/src` charges as UI-free (below), summed, minus the files [`BASELINE_FILE`] signs for with `!exempt <path> <reason>` lines. It is recorded as the `crates/ui-egui` entry of that file, on the same [`Policy`] as the size and cycle ratchets: over the ceiling fails, more than [`SLACK`] below it asks for `--tighten`, and a raise is two signed edits.
//!
//! # What is charged
//!
//! Per file, by how densely its production lines name the UI library:
//!
//! - no line names it: the whole file;
//! - fewer than one line in [`DENSITY`] names it: the lines of every item (and every `impl`/`trait`/`mod` member) that names no UI identifier, as [`items`] splits them;
//! - otherwise: nothing.
//!
//! A dense file is a UI module with helpers; below the cut the file is logic with a UI seam, so only the items that name the library are UI.
//!
//! # What counts as naming the library
//!
//! Exactly what the headless guard forbids below `ui-egui` for the UI toolkit, asked through its own matcher ([`headless::forbidden_on`], entries marked [`headless::UI_TOOLKIT`]): a whole identifier, comments stripped with quotes respected, so the two guards cannot disagree and `timeframe` is not `eframe`. The test is over [`size::production_source`], so a name only a test module carries does not count. A name a `use` rooted at the library binds (`use eframe::egui::{self, Rect}` binds `egui` and `Rect`) is a UI name too; [`items`] owns that list.
//!
//! The rule is lexical. It errs toward charging a file that reaches the library only through a re-export (`use crate::prelude::Ui`); the fix is to name the import. In the other direction a name that is not a use (`use eframe::egui as _;`, a block comment, a string) keeps a file off the books, as does padding past the density cut; a string literal spelling `egui` counts toward density, and a bound name is matched bare, so a domain `engine::Event` beside `use egui::Event` reads as UI. The diff shows those lines to a reviewer.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::exemption::{self, Exemption};
use crate::ratchet::{Baseline, EXEMPT_DIRECTIVE, Policy, Unmeasured};
use crate::{headless, size};

pub mod items;

/// The recorded ceiling, its budget, and the signed exceptions: `!exempt <path> <reason>` per line.
pub const BASELINE_FILE: &str = "crates/guards/ui-free-baseline.txt";

/// The one baseline entry: the UI crate, whose UI-free total is rationed.
pub const ENTRY: &str = "crates/ui-egui";

/// The source tree the total is taken over.
const SOURCE: &str = "crates/ui-egui/src/";

/// How far below its ceiling the total may sit before the entry must be tightened; the size ratchet's number.
pub const SLACK: usize = 200;

/// The density cut: a file with a UI line is charged per item while
/// `ui_lines * DENSITY < production_lines`, and nothing at or above it.
pub const DENSITY: usize = 100;

/// What the guard asks for when the total is over, or far under, its ceiling.
pub const REMEDY: &str = "Over the ceiling, the UI crate gained code in items that never name \
    the UI library. Such code belongs below `ui-egui`: in its headless owner, where the headless guard \
    scans it and backtest and the bot can reuse it, or, when it is shell wiring (threads, feed \
    links, the control listener, OS calls), in a shell-layer crate ranked below `ui-egui` (`SHELL_LAYER` in \
    crates/guards/src/graph.rs) — move it there, or move as many UI-free lines out \
    of crates/ui-egui in the same change. A file only `ui-egui` can hold is exempted by one \
    `!exempt <path> <reason>` line in crates/guards/ui-free-baseline.txt; a deliberate raise is a new file in \
    crates/guards/ui-free-baseline.d/ named for the branch, `crates/ui-egui +N` and `!budget +N` with \
    a comment saying why, never an edit to the baseline. A total that fell needs no argument: `cargo run -p quantick-guards -- \
    --tighten` writes the new number.";

/// What the guard asks for when the budget has fallen far below the entry it caps; not [`REMEDY`], which would ask for a raise never made.
pub const BUDGET_SLACK_REMEDY: &str = "The recorded ceiling fell and the !budget has not caught \
    up. Nothing has to be argued: `cargo run -p quantick-guards -- --tighten` writes the new \
    total, and only ever downward.";

/// What the guard asks for when the baseline itself cannot be read as data.
pub const BASELINE_REMEDY: &str = "crates/guards/ui-free-baseline.txt could not be read as data, \
    so no ceiling was checked. Every line is blank, a `#` comment, the one `!budget <count>` \
    directive, an `!exempt <path> <reason>` line, or `crates/ui-egui <count>`. Fix the line the \
    finding names.";

/// What the guard asks for when the total could not be taken at all; neither ceiling remedy applies.
pub const UNMEASURED_REMEDY: &str = "The UI-free total could not be taken, so no ceiling was \
    checked: a path under crates/ui-egui/src could not be listed, read or decoded. Fix the path the \
    finding names. Until then the guard is not reporting a clean tree; it is reporting that it \
    could not look.";

/// What the guard asks for when an exemption line is malformed or stale.
pub const EXEMPTION_REMEDY: &str = "Every `!exempt` line in crates/guards/ui-free-baseline.txt is \
    `!exempt <path> <reason>`: a crates/ui-egui/src file that must be UI-free and must live \
    in `ui-egui`, and why. An exemption whose file is gone or is now charged nothing permits \
    nothing — delete the line.";

/// This guard's ratchet: the shared mechanism, with this guard's wording.
pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    // Zero: the one entry is always required, so a missing `crates/ui-egui` line is a finding.
    threshold: 0,
    slack: SLACK,
    // One entry, so the budget moves exactly when the entry does.
    budget_slack: SLACK,
    // Zero: the budget sums signed permissions, and a raise is an act.
    budget_headroom: 0,
    unit: "UI-free production lines",
    remedy: REMEDY,
    budget_remedy: REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// Whether any code of this production source names the UI library, as the headless guard's matcher reads it.
pub fn names_ui(production: &[&str]) -> bool {
    production.iter().any(|line| {
        headless::forbidden_on(line)
            .iter()
            .any(|forbidden| forbidden.because == headless::UI_TOOLKIT)
    })
}

/// The production lines this source is charged (see the module doc).
pub fn charged(production: &[&str]) -> usize {
    let named = items::ui_flags(production);
    let ui = named.iter().filter(|named| **named).count();
    if ui == 0 {
        production.len()
    } else if ui * DENSITY < production.len() {
        items::charged_lines(production, &named)
    } else {
        0
    }
}

/// Read the exemptions. A malformed line is a finding and no exemption.
fn exemptions(root: &Path) -> Result<(Vec<Exemption>, Vec<Finding>), GuardError> {
    let directive = Some(EXEMPT_DIRECTIVE);
    exemption::read(root, BASELINE_FILE, directive, EXEMPTION_REMEDY, &|path| {
        (!path.starts_with(SOURCE) || !path.ends_with(".rs"))
            .then(|| format!("exempts {path}, which is not under {SOURCE}"))
    })
}

/// Every production file under [`SOURCE`] with its charged lines, sorted by path.
///
/// The walk and the definition of production are the size guard's. An error rather than a smaller list when anything under `crates/ui-egui` could not be read.
fn files(root: &Path) -> Result<Vec<(String, usize)>, Unmeasured> {
    let mut missed = Vec::new();
    let mut files = Vec::new();
    for (path, _) in size::measure_under(root, SOURCE)? {
        match fs::read_to_string(root.join(&path)) {
            Ok(source) => {
                let charged = charged(&size::production_source(&source));
                files.push((path, charged));
            }
            Err(e) => missed.push(format!("  {path}: could not be read: {e}")),
        }
    }
    if missed.is_empty() {
        Ok(files)
    } else {
        Err(Unmeasured { missed })
    }
}

/// The total the ratchet rations: charged production lines under [`SOURCE`], less the exempt files.
fn total(files: &[(String, usize)], exempt: &[Exemption]) -> usize {
    files
        .iter()
        .filter(|(path, ..)| !exempt.iter().any(|e| &e.key == path))
        .map(|(_, charged)| charged)
        .sum()
}

/// The rationed total today; an error rather than a smaller number when the walk or the exemption list could not be read.
pub fn measured(root: &Path) -> Result<usize, Unmeasured> {
    let files = files(root)?;
    let (exempt, _) = exemptions(root).map_err(|problem| Unmeasured {
        missed: vec![problem.to_string()],
    })?;
    Ok(total(&files, &exempt))
}

/// Every way the tree, the exemptions and the recorded ceiling disagree.
pub fn check(root: &Path) -> Vec<Finding> {
    let recorded: Baseline = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    let (exempt, mut findings) = match exemptions(root) {
        Ok(read) => read,
        Err(problem) => return vec![Finding::new(problem.to_string(), EXEMPTION_REMEDY)],
    };
    let files = match files(root) {
        Ok(files) => files,
        Err(unmeasured) => {
            findings.push(Finding::new(format!("  {unmeasured}"), UNMEASURED_REMEDY));
            return findings;
        }
    };
    for exemption in &exempt {
        let stale = match files.iter().find(|(path, ..)| path == &exemption.key) {
            None => Some("is not a production file under crates/ui-egui/src"),
            Some((_, 0)) => Some("is charged nothing"),
            Some(_) => None,
        };
        if let Some(stale) = stale {
            findings.push(Finding::new(
                format!(
                    "  {BASELINE_FILE}:{}: {} {stale} — delete the line",
                    exemption.line, exemption.key
                ),
                EXEMPTION_REMEDY,
            ));
        }
    }
    let counts = [(ENTRY.to_owned(), total(&files, &exempt))];
    findings.extend(POLICY.against(&recorded, &counts, 0, &|path| path == ENTRY));
    findings
}

/// The edit-time question: the quantity sums the whole source tree, so a write under it or to its baseline asks the whole question.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let in_scope =
        (relative.starts_with(SOURCE) && size::tracked(relative)) || POLICY.owns(relative);
    if in_scope { check(root) } else { Vec::new() }
}

/// Lower the entry, and the budget with it, once the total has fallen more than [`SLACK`] below. Refused when the tree could not be measured whole.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    let total =
        measured(root).map_err(|unmeasured| GuardError::unmeasured("app-ui-free", unmeasured))?;
    POLICY.tighten(root, &[(ENTRY.to_owned(), total)], 0)
}

#[cfg(test)]
mod tests;
