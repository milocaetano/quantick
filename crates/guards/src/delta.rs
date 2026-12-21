//! Merge-base comparisons for aggregate ratchets. All Git work belongs to the caller.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::error::GuardError;
use crate::ratchet::{Baseline, Policy, Unmeasured};
use crate::{Delta, Finding, Guard, Ratchet};

const REMEDY: &str = "Compare with the checked-out merge base and add this branch's signed \
    growth to a new baseline fragment. Existing fragments and base data must remain intact; \
    use --tighten --fold for a downward-only consolidation.";

/// Whether any of a guard's ratchets takes a delta check.
pub fn applies(guard: &Guard) -> bool {
    guard.ratchets.iter().any(|ratchet| ratchet.delta.is_some())
}

/// A measurement that failed, as the error a delta check reports.
pub fn invalid(error: Unmeasured) -> GuardError {
    GuardError::invalid(error.to_string())
}

fn counts(root: &Path, ratchet: &Ratchet) -> Result<BTreeMap<String, usize>, GuardError> {
    match ratchet.delta {
        Some(Delta::Scalar(label)) => (ratchet.measured)(root)
            .map(|value| BTreeMap::from([(label.to_owned(), value)]))
            .map_err(invalid),
        Some(Delta::Each(counts)) => Ok(counts(root)?.into_iter().collect()),
        None => Err(GuardError::located(
            ratchet.name,
            "not an aggregate delta ratchet",
        )),
    }
}

/// Existing absolute and structural checks remain authoritative. A cleanup
/// finding is this branch's to pay only when the base was clean: once a
/// branch's shrink takes a ratchet more than its slack below the ceiling, it
/// is asked for `--tighten`. Drift a loose base already carried is legacy,
/// so its cleanup findings are dropped as before — per ratchet, so one
/// ratchet's loose base never excuses another's cleanup in the same guard.
pub fn check(root: &Path, base: &Path, guard: &Guard) -> Vec<Finding> {
    let mut findings = (guard.check)(root);
    if !applies(guard) {
        return findings;
    }
    let base = match renamed::view(base) {
        Ok(view) => view,
        Err(error) => {
            findings.push(Finding::new(error.to_string(), REMEDY));
            return findings;
        }
    };
    let base = base.as_path();
    let mut base_findings = None;
    for ratchet in guard.ratchets.iter().filter(|r| r.delta.is_some()) {
        // Compared first, so the base is a valid separate checkout before it is scanned.
        let compared = compare(root, base, ratchet);
        let policy = ratchet.policy;
        if compared.is_ok() && findings.iter().any(|finding| policy.cleaned(finding)) {
            let base_findings = base_findings.get_or_insert_with(|| (guard.check)(base));
            if base_findings.iter().any(|finding| policy.cleaned(finding)) {
                findings.retain(|finding| !policy.cleaned(finding));
            }
        }
        if let Err(error) = compared {
            findings.push(Finding::new(error.to_string(), REMEDY));
        }
    }
    findings
}

fn compare(root: &Path, base: &Path, ratchet: &Ratchet) -> Result<(), GuardError> {
    if base.as_os_str().is_empty() {
        return Err(GuardError::invalid("base root must not be empty"));
    }
    let head_path = root
        .canonicalize()
        .map_err(|error| GuardError::io("head root", error))?;
    let base_path = base
        .canonicalize()
        .map_err(|error| GuardError::io("base root", error))?;
    if head_path == base_path {
        return Err(GuardError::invalid(
            "base root must be a separate checkout from the head",
        ));
    }
    let policy = ratchet.policy;
    let old_counts = counts(base, ratchet)?;
    let new_counts = counts(root, ratchet)?;
    if !crate::guard_manifest::has_section(base, policy.baseline_file, policy.section)? {
        // A ratchet this branch introduces: the base signed nothing, so no
        // entry may grow past what the base measures.
        return grown(ratchet, &old_counts, &new_counts, |_, _| (0, 0));
    }
    let before = policy.baseline(base)?;
    let after = policy.baseline(root)?;
    let folded = validate_fragments(root, base, policy, &before, &after)?;
    for entry in &after.entries {
        if before.entry(&entry.path).is_none()
            && !old_counts.contains_key(&entry.path)
            && !new_counts.contains_key(&entry.path)
        {
            return Err(GuardError::located(
                ratchet.name,
                format!("fragment names an unmeasured entry {}", entry.path),
            ));
        }
    }
    grown(ratchet, &old_counts, &new_counts, |key, old| {
        let permission = if folded {
            0
        } else {
            ceiling(&after, key) - ceiling(&before, key)
        };
        // A cut is judged by the absolute ceiling, a raise by the delta:
        // `--tighten` cuts the branch's shrink plus the drift the base
        // inherited, so a cut may overstate the growth by up to that drift.
        // The allowance caps at zero, so a cut never licenses growth.
        let allowance = if permission < 0 {
            let drift = (ceiling(&before, key) - old as i128).max(0);
            permission + (-permission).min(drift)
        } else {
            permission
        };
        (permission, allowance)
    })
}

/// Every entry that grew past what `signed` allows it: `(permission,
/// allowance)` for a key.
fn grown(
    ratchet: &Ratchet,
    old_counts: &BTreeMap<String, usize>,
    new_counts: &BTreeMap<String, usize>,
    signed: impl Fn(&str, usize) -> (i128, i128),
) -> Result<(), GuardError> {
    let keys: BTreeSet<_> = old_counts.keys().chain(new_counts.keys()).collect();
    let mut problems = Vec::new();
    for key in keys {
        let old = old_counts.get(key).copied().unwrap_or(0);
        let new = new_counts.get(key).copied().unwrap_or(0);
        // Entries at or under the threshold stay outside the policy.
        if old <= ratchet.policy.threshold && new <= ratchet.policy.threshold {
            continue;
        }
        let growth = new as i128 - old as i128;
        let (permission, allowance) = signed(key, old);
        if growth > allowance {
            problems.push(format!(
                "{}: {key} grew by {growth}, this branch signed {permission}",
                ratchet.name
            ));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(GuardError::invalid(problems.join("\n")))
    }
}

fn ceiling(baseline: &Baseline, key: &str) -> i128 {
    baseline.entry(key).map_or(0, |entry| entry.ceiling as i128)
}

fn read(root: &Path, relative: &str) -> Result<Vec<u8>, GuardError> {
    fs::read(root.join(relative)).map_err(|error| GuardError::io(relative, error))
}

/// A baseline's `!budget` and entry lines, as the ratchet parser reads them:
/// comments, blanks, and `!shape` lines move no number.
fn numbers(root: &Path, relative: &str, section: &str) -> Result<Vec<String>, GuardError> {
    let lines = crate::guard_manifest::read_section(root, relative, section)?;
    let kept = lines
        .iter()
        .map(|l| l.raw.as_str())
        .filter(|line| !crate::ratchet::foreign(line));
    let content = kept.map(|line| line.split('#').next().unwrap_or("").trim());
    Ok(content
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

fn validate_fragments(
    root: &Path,
    base: &Path,
    policy: &Policy,
    before: &Baseline,
    after: &Baseline,
) -> Result<bool, GuardError> {
    let old_budget = before
        .budget
        .as_ref()
        .ok_or_else(|| GuardError::invalid("base has no !budget"))?
        .allowed;
    let new_budget = after
        .budget
        .as_ref()
        .ok_or_else(|| GuardError::invalid("head has no !budget"))?
        .allowed;
    let file = policy.baseline_file;
    let baseline_changed =
        numbers(root, file, policy.section)? != numbers(base, file, policy.section)?;
    // A fold consumes all fragments into one baseline, preserving or lowering
    // every effective ceiling. It cannot authorize any growth.
    let unchanged_fold = !before.raise_files.is_empty()
        && old_budget == new_budget
        && before.entries.len() == after.entries.len()
        && after
            .entries
            .iter()
            .all(|entry| entry.ceiling as i128 == ceiling(before, &entry.path));
    let fold = (baseline_changed || unchanged_fold)
        && after.raise_files.is_empty()
        && new_budget <= old_budget
        && after
            .entries
            .iter()
            .all(|entry| entry.ceiling as i128 <= ceiling(before, &entry.path));
    if fold {
        return Ok(true);
    }
    if baseline_changed {
        return Err(GuardError::located(
            policy.baseline_file,
            "baseline changed outside a downward fold",
        ));
    }
    for file in &before.raise_files {
        if read(root, file)? != read(base, file)? {
            return Err(GuardError::located(file, "existing fragment was changed"));
        }
    }
    Ok(false)
}

mod renamed;

#[cfg(test)]
mod tests;
