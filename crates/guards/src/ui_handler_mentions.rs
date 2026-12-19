//! How often the UI crate's production code names `quantick_control_handlers`,
//! rationed.
//!
//! The UI sends every write as a `UiCommand`; what is left of its use of
//! control-handlers is read helpers and port impls. Each mention is a
//! precedent the next change copies, so the count is a ratchet: every whole
//! word `quantick_control_handlers` in the production view of
//! `crates/ui-egui/src` ([`window_reach::production`]: comments and literals
//! blanked, test files skipped, `#[cfg(test)]` items blanked). The slack is
//! zero both ways, as for [`window_reach`].

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::ratchet::{Policy, Unmeasured};
use crate::size;
use crate::type_size::lex;
use crate::window_reach::{self, words};

/// The baseline entry holding the ceiling, and the policy section.
pub const LABEL: &str = "ui-handler-mentions";

const SOURCE: &str = "crates/ui-egui/src";
const CRATE: &str = "quantick_control_handlers";

/// What the guard asks for when the count grows.
pub const REMEDY: &str = "crates/ui-egui names quantick_control_handlers more often than its \
    signed ceiling. Do not add a mention: send a write as a UiCommand, and read through a port \
    or read helper the UI already uses. A deliberate raise is a file \
    crates/guards/raises/ui-handler-mentions--<branch>.txt holding `ui-handler-mentions +N` \
    under a `#` comment saying why; the manifest stays as it is. A count that fell needs no \
    argument: `cargo run -p quantick-guards -- --tighten` writes the new ceiling.";

const BUDGET_SLACK_REMEDY: &str = "The ui-handler-mentions ceiling fell and the !budget has not \
    caught up: `cargo run -p quantick-guards -- --tighten` writes it, only ever downward.";

const BASELINE_REMEDY: &str = "The [ui-handler-mentions] section of crates/guards/manifest.txt \
    could not be read: every line is blank, a `#` comment, `!budget <count>` or \
    `ui-handler-mentions <count>`. Fix the line the finding names.";

const UNMEASURED_REMEDY: &str = "A path under crates/ui-egui/src could not be listed, read or \
    decoded, so the mentions were not counted. Fix the path the finding names.";

/// This guard's ratchet: the shared mechanism, with this guard's wording.
pub const POLICY: Policy = Policy {
    baseline_file: crate::guard_manifest::MANIFEST_FILE,
    section: LABEL,
    threshold: 0,
    slack: 0,
    budget_slack: 0,
    budget_headroom: 0,
    unit: "mentions of quantick_control_handlers",
    remedy: REMEDY,
    budget_remedy: REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// The mentions in one file's production view, one per occurrence.
pub fn mentions_of(source: &str) -> usize {
    words(&window_reach::production(source), CRATE).count()
}

/// Every mention in `crates/ui-egui/src`.
pub fn measured(root: &Path) -> Result<usize, Unmeasured> {
    let (mut found, mut missed) = (Vec::new(), Vec::new());
    window_reach::files(root, SOURCE, &mut found, &mut missed);
    let mut total = 0;
    for path in &found {
        match fs::read(root.join(path)).map(String::from_utf8) {
            Ok(Ok(source)) => total += mentions_of(&source),
            Ok(Err(_)) => missed.push(format!("  {path}: does not decode as UTF-8")),
            Err(e) => missed.push(format!("  {path}: could not be read: {e}")),
        }
    }
    if missed.is_empty() {
        Ok(total)
    } else {
        Err(Unmeasured { missed })
    }
}

/// Every way the tree and the recorded ceiling disagree.
pub fn check(root: &Path) -> Vec<Finding> {
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    let count = match measured(root) {
        Ok(count) => count,
        Err(unmeasured) => return vec![Finding::new(format!("  {unmeasured}"), UNMEASURED_REMEDY)],
    };
    let mut findings: Vec<Finding> = POLICY
        .verdict(recorded.entry(LABEL), LABEL, count)
        .into_iter()
        .collect();
    findings.extend(POLICY.budget_verdict(&recorded, 0));
    findings.extend(
        recorded
            .entries
            .iter()
            .filter(|entry| entry.path != LABEL)
            .map(|entry| POLICY.stale(&entry.path)),
    );
    findings
}

/// The whole check, for an edit to a counted file or the baseline.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let counted =
        relative.starts_with(SOURCE) && size::tracked(relative) && !lex::is_test_file(relative);
    if counted || POLICY.owns(relative) {
        check(root)
    } else {
        Vec::new()
    }
}

/// Lower the ceiling to the count, and the budget with it, when it fell.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    let count = measured(root).map_err(|unmeasured| GuardError::unmeasured(LABEL, unmeasured))?;
    POLICY.tighten(root, &[(LABEL.to_owned(), count)], 0)
}

#[cfg(test)]
mod tests;
