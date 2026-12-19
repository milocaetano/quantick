//! UI-free code in the UI crate, rationed.
//!
//! `ui-egui` is the only crate allowed to know the UI library, and the only one
//! the [`headless`](crate::headless) guard does not scan. So a module that
//! never names the library — a paper account, a gateway server, an
//! idempotency store — can live in `ui-egui` for ever with no wall-clock rule, no
//! UI rule and no second consumer, and every change to it rebuilds the
//! largest crate in the workspace. Nothing stopped that code from
//! accumulating: `--report` measured it and enforced nothing.
//!
//! This guard caps it. The quantity is the production lines `crates/ui-egui/src`
//! charges as UI-free (below), summed, minus the files [`BASELINE_FILE`]
//! signs for with `!exempt <path> <reason>` lines. It is recorded once, as
//! the `crates/ui-egui` entry of that file, on the same [`Policy`] the context
//! and cycle ratchets run on: over the ceiling fails, more than [`SLACK`] below
//! it asks for `--tighten`, and a raise is one signed fragment a reviewer can
//! argue with.
//!
//! # What is charged
//!
//! Per file, by how densely its production lines name the UI library:
//!
//! - no line names it: the whole file;
//! - fewer than one line in [`DENSITY`] names it: the lines of every item
//!   (and every `impl`/`trait`/`mod` member) that names no UI identifier, as
//!   [`items`] splits them;
//! - otherwise: nothing.
//!
//! The dense case is a UI module with helpers: its helpers sit next to the
//! painter that calls them, and counting lines that merely do not spell the
//! library — `ui.label(...)` does not — scored 97% of `ui-egui` as portable.
//! Charging per item everywhere is wrong for the same reason: it scores 46k
//! of 77k lines, because it counts the fields, calls and input `ui-egui` is
//! supposed to keep. Below the cut the file is logic with a UI seam: the one
//! item that takes an `egui::Rect` is UI, the rest is the seam's logic, and
//! charging the file whole used to let one signature take a thousand lines
//! off the books.
//!
//! # What counts as naming the library
//!
//! Exactly what the headless guard forbids below `ui-egui` for the UI toolkit,
//! asked through its own matcher ([`headless::forbidden_on`], entries marked
//! [`headless::UI_TOOLKIT`]): a whole identifier, comments stripped with
//! quotes respected. One list and one matcher, so the two guards cannot
//! disagree — this one never tells an author to move a file into a headless
//! crate that the other would reject. So `timeframe` is not `eframe`, and a
//! comment is not a reference: `//! drawn with egui elsewhere` is prose, and
//! if it counted, one comment line would take a whole file off the books.
//! The test is over [`size::production_source`], so a UI name only a test
//! module carries does not make a file UI code either.
//!
//! A name a `use` rooted at the library binds (`use eframe::egui::{self,
//! Rect}` binds `egui` and `Rect`) is a UI name too, so a file painting with a
//! bare `Rect` reads as UI code; [`items`] owns that list.
//!
//! The rule errs toward charging: a UI file that reaches the library only
//! through a re-export (`use crate::prelude::Ui`) is counted as UI-free. That
//! is the direction a ratchet may err in, and the fix is to name the import.
//!
//! The rule is lexical, so the other direction exists too: a name that is
//! not a use — an unused `use eframe::egui as _;`, the name inside a block
//! comment or a string — keeps a file off the books. No scan short of the
//! compiler tells a use from a mention; the diff shows the line, and that is
//! a reviewer's finding. Padding a file with toolkit names past the density
//! cut frees it the same way, and the diff shows those lines too. A string
//! literal spelling `egui` counts toward that density, as it always counted
//! toward presence; and a name a toolkit `use` binds is matched bare, so a
//! domain `engine::Event` beside `use egui::Event` reads as a UI line.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::exemption::{self, Exemption};
use crate::ratchet::{Baseline, EXEMPT_DIRECTIVE, Policy, Unmeasured};
use crate::{headless, size};

pub mod items;

/// The recorded ceiling, its budget, and the signed exceptions:
/// `!exempt <path> <reason>` per line.
pub const BASELINE_FILE: &str = crate::guard_manifest::MANIFEST_FILE;

/// The one baseline entry: the UI crate, whose UI-free total is rationed.
pub const ENTRY: &str = "crates/ui-egui";

/// The source tree the total is taken over.
const SOURCE: &str = "crates/ui-egui/src/";

/// How far below its ceiling the total may sit before the entry must be
/// tightened: a ceiling that must move on every deleted line is a ceiling
/// that turns every unrelated change into a baseline conflict.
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
    `!exempt <path> <reason>` line in the [app-ui-free] section of crates/guards/manifest.txt; a deliberate raise is a new file in \
    crates/guards/raises/app-ui-free--<branch>.txt, `crates/ui-egui +N` with \
    a comment saying why, never an edit to the baseline. A total that fell needs no argument: `cargo run -p quantick-guards -- \
    --tighten` writes the new number.";

/// What the guard asks for when the budget has fallen far below the entry it
/// caps: good news with the number already computed, and deliberately not
/// [`REMEDY`], which would tell an author to pay for a raise never made.
pub const BUDGET_SLACK_REMEDY: &str = "The recorded ceiling fell and the !budget has not caught \
    up. Nothing has to be argued: `cargo run -p quantick-guards -- --tighten` writes the new \
    total, and only ever downward.";

/// What the guard asks for when the baseline itself cannot be read as data.
pub const BASELINE_REMEDY: &str = "The [app-ui-free] section of crates/guards/manifest.txt could not be read as data, \
    so no ceiling was checked. Every line is blank, a `#` comment, the one `!budget <count>` \
    directive, an `!exempt <path> <reason>` line, or `crates/ui-egui <count>`. Fix the line the \
    finding names.";

/// What the guard asks for when the total could not be taken at all. Neither
/// ceiling remedy applies: nothing grew and nothing shrank that anyone knows.
pub const UNMEASURED_REMEDY: &str = "The UI-free total could not be taken, so no ceiling was \
    checked: a path under crates/ui-egui/src could not be listed, read or decoded. Fix the path the \
    finding names. Until then the guard is not reporting a clean tree; it is reporting that it \
    could not look.";

/// What the guard asks for when an exemption line is malformed or stale.
pub const EXEMPTION_REMEDY: &str = "Every `!exempt` line in the [app-ui-free] section of crates/guards/manifest.txt is \
    `!exempt <path> <reason>`: a crates/ui-egui/src file that must be UI-free and must live \
    in `ui-egui`, and why. An exemption whose file is gone or is now charged nothing permits \
    nothing — delete the line.";

/// This guard's ratchet: the shared mechanism, with this guard's wording.
pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    section: "app-ui-free",
    // Zero: the one entry is always required, so a missing `crates/ui-egui` line
    // is a finding rather than a free pass.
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

/// Whether any code of this production source names the UI library, as the
/// headless guard's matcher reads it (see the module doc).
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

/// Read the exemptions. A malformed line is a finding and no exemption, so a
/// typo can never widen the list.
fn exemptions(root: &Path) -> Result<(Vec<Exemption>, Vec<Finding>), GuardError> {
    let directive = Some(EXEMPT_DIRECTIVE);
    let (file, section) = if root.join(BASELINE_FILE).is_file() {
        (BASELINE_FILE, Some(POLICY.section))
    } else if root.join("crates/guards/ui-free-baseline.txt").is_file() {
        ("crates/guards/ui-free-baseline.txt", None)
    } else {
        (BASELINE_FILE, Some(POLICY.section))
    };
    exemption::read(root, file, section, directive, EXEMPTION_REMEDY, &|path| {
        (!path.starts_with(SOURCE) || !path.ends_with(".rs"))
            .then(|| format!("exempts {path}, which is not under {SOURCE}"))
    })
}

/// Every production file under [`SOURCE`] with its charged lines, sorted by
/// path.
///
/// The walk and the definition of production are the size guard's, so the
/// two ratchets can never disagree about which lines ship. An error rather
/// than a smaller list when anything under `crates/ui-egui` could not be read:
/// a partial walk is the flattering number.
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

/// The total the ratchet rations: charged production lines under
/// [`SOURCE`], less the exempt files.
fn total(files: &[(String, usize)], exempt: &[Exemption]) -> usize {
    files
        .iter()
        .filter(|(path, ..)| !exempt.iter().any(|e| &e.key == path))
        .map(|(_, charged)| charged)
        .sum()
}

/// The rationed total today, for [`crate::report`] and the registry. An
/// error when the walk or the exemption list could not be read, never a
/// smaller number.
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

/// The edit-time question. The quantity is a sum over the whole source
/// tree, so a write to any file under it — or to its baseline — asks the
/// whole question; anything else is out of scope.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let in_scope =
        (relative.starts_with(SOURCE) && size::tracked(relative)) || POLICY.owns(relative);
    if in_scope { check(root) } else { Vec::new() }
}

/// Lower the entry, and the budget with it, once the total has fallen more
/// than [`SLACK`] below. Refused when the tree could not be measured whole:
/// a partial walk would write a ceiling the real tree is already over.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    let total =
        measured(root).map_err(|unmeasured| GuardError::unmeasured("app-ui-free", unmeasured))?;
    POLICY.tighten(root, &[(ENTRY.to_owned(), total)], 0)
}

#[cfg(test)]
mod tests;
