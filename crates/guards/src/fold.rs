//! Consolidate signed fragments into their baselines without raising any ceiling.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::GUARDS;
use crate::error::GuardError;
use crate::guard_manifest;
use crate::ratchet::Policy;

/// Validate every baseline before rewriting any, then delete consumed fragments.
/// This is a plain rewrite: after an I/O failure, restore affected files from Git
/// before retrying. It deliberately provides no crash recovery or concurrent writer.
pub fn run(root: &Path) -> Result<(), GuardError> {
    let pending = GUARDS
        .iter()
        .flat_map(|guard| guard.ratchets)
        .map(|ratchet| prepare(root, ratchet.policy))
        .collect::<Result<Vec<_>, _>>()?;
    let mut manifest_updates: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut standalone: Vec<(String, String)> = Vec::new();
    let mut to_remove: Vec<String> = Vec::new();
    for (baseline, section, text, fragments) in pending {
        if fragments.is_empty() {
            continue;
        }
        if section.is_empty() {
            standalone.push((baseline, text));
        } else {
            manifest_updates
                .entry(baseline)
                .or_default()
                .insert(section, text);
        }
        to_remove.extend(fragments);
    }
    for (file, updates) in manifest_updates {
        guard_manifest::rewrite_sections(root, &file, &updates)?;
    }
    for (baseline, text) in standalone {
        fs::write(root.join(&baseline), text).map_err(|error| GuardError::io(&baseline, error))?;
    }
    for fragment in to_remove {
        fs::remove_file(root.join(&fragment)).map_err(|error| GuardError::io(&fragment, error))?;
    }
    Ok(())
}

fn prepare(
    root: &Path,
    policy: &Policy,
) -> Result<(String, String, String, Vec<String>), GuardError> {
    let mut baseline = policy.baseline(root)?;
    let budget = baseline
        .budget
        .as_ref()
        .ok_or_else(|| GuardError::located(policy.baseline_file, "missing !budget"))?
        .allowed;
    let lines = guard_manifest::read_section(root, policy.baseline_file, policy.section)?;
    let mut text = String::new();
    for line in lines
        .iter()
        .map(|l| l.raw.as_str())
        .filter(|line| line.trim_start().starts_with('#') || crate::ratchet::foreign(line))
    {
        text.push_str(&format!("{line}\n"));
    }
    // One entry is its own budget, so a fold drops the line that repeats it
    // (or caps it with headroom); a budget below the entry is kept, to fail.
    let own_budget = matches!(baseline.entries.as_slice(), [only] if only.ceiling <= budget);
    if !own_budget {
        text.push_str(&format!("!budget {budget}\n"));
    }
    baseline.entries.sort_by(|a, b| a.path.cmp(&b.path));
    for entry in &baseline.entries {
        text.push_str(&format!("{} {}\n", entry.path, entry.ceiling));
    }
    if !policy.section.is_empty() {
        text.push('\n');
    }
    Ok((
        policy.baseline_file.to_owned(),
        policy.section.to_owned(),
        text,
        baseline.raise_files,
    ))
}

#[cfg(test)]
#[path = "fold_tests.rs"]
mod fold_tests;
