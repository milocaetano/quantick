//! Consolidate signed fragments into their baselines without raising any ceiling.

use std::fs;
use std::path::Path;

use crate::GUARDS;
use crate::error::GuardError;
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
    for (baseline, text, fragments) in pending {
        if fragments.is_empty() {
            continue;
        }
        fs::write(root.join(&baseline), text).map_err(|error| GuardError::io(&baseline, error))?;
        for fragment in fragments {
            fs::remove_file(root.join(&fragment))
                .map_err(|error| GuardError::io(&fragment, error))?;
        }
    }
    Ok(())
}

fn prepare(root: &Path, policy: &Policy) -> Result<(String, String, Vec<String>), GuardError> {
    let mut baseline = policy.baseline(root)?;
    let budget = baseline
        .budget
        .as_ref()
        .ok_or_else(|| GuardError::located(policy.baseline_file, "missing !budget"))?
        .allowed;
    let original = fs::read_to_string(root.join(policy.baseline_file))
        .map_err(|error| GuardError::io(policy.baseline_file, error))?;
    let mut text = String::new();
    for line in original
        .lines()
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
    Ok((policy.baseline_file.to_owned(), text, baseline.raise_files))
}

#[cfg(test)]
#[path = "fold_tests.rs"]
mod fold_tests;
