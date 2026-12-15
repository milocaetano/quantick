//! A ratchet for the files injected into an agent session: `CLAUDE.md`, `AGENTS.md` and skill files.
//!
//! A context file has a ceiling, growth past it must be signed in the baseline with a
//! reason, and a budget caps the whole tracked weight (every ceiling plus every tracked
//! file too small to need one), so splitting a file into sub-threshold pieces saves
//! nothing. The mechanism is [`ratchet`], shared with the
//! [`size`](crate::size) guard; this module contributes the scan and the numbers.
//!
//! # Skills are charged per invocation
//!
//! A skill's body loads only when that skill is invoked. Each skill directory is
//! measured as one unit (its `SKILL.md` plus every reference beside it) against its own
//! ceiling. The budget sums only what every session pays: the root instructions,
//! `.agents/references/` and the `docs/workflow/` contracts.
//!
//! # Why bytes rather than lines
//!
//! Bytes track the cost being rationed (roughly four to a token) and cannot be gamed by
//! reflowing wrapped prose.
//!
//! # What is in scope
//!
//! The files a session loads: `CLAUDE.md`, `AGENTS.md`, every `.md` under the Claude and
//! Codex instruction trees, and the `docs/workflow/` contracts. `docs/workflow/evidence/`
//! and `GOAL.md` records are excluded.
//!
//! # Links
//!
//! `links` fails a relative Markdown link, in the entrypoints, `.claude/skills/`,
//! `.agents/` and `docs/`, whose target file is missing.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::ratchet::{self, Baseline, Policy};

mod links;

/// Bytes above which a context file must carry a baseline entry (about 2,500 tokens).
pub const THRESHOLD: usize = 10_000;

/// How far below its ceiling a tracked file may sit before the entry must be tightened.
pub const SLACK: usize = 1_000;

/// The recorded ceilings, as a workspace-relative path.
pub const BASELINE_FILE: &str = "crates/guards/context-baseline.txt";

/// How far below the budget the tracked total may sit before the budget must come down.
///
/// The other direction is [`BUDGET_HEADROOM`]; both exist because the budget counts
/// *measured* bytes, so an ordinary sentence moves the total.
pub const BUDGET_SLACK: usize = 4_000;

/// How far *over* the budget the tracked total may go before it is a finding.
///
/// Not zero, so an ordinary one-paragraph edit does not force a baseline edit; the
/// ratchet still catches real growth.
pub const BUDGET_HEADROOM: usize = 2_000;

/// The directories that carry agent instructions.
///
/// Each carries its trailing slash so a prefix test is a directory test
/// (`.claude/skills-old/` must not match).
const INSTRUCTION_DIRS: [&str; 3] = [".claude/skills/", ".agents/", "docs/workflow/"];

/// The context files that are not skills, relative to the workspace root.
const ROOT_FILES: [&str; 2] = ["CLAUDE.md", "AGENTS.md"];

/// The directories whose children are skills, each loaded only on invocation.
const SKILL_ROOTS: [&str; 2] = [".claude/skills/", ".agents/skills/"];

/// The skill directory a path belongs to, with a trailing slash, or `None` outside
/// every skill. A skill directory's own path maps to itself.
pub fn skill_unit(relative: &str) -> Option<String> {
    SKILL_ROOTS.iter().find_map(|root| {
        let rest = relative.strip_prefix(root)?;
        let (name, _) = rest.split_once('/')?;
        (!name.is_empty()).then(|| format!("{root}{name}/"))
    })
}

/// Whether a measured path is charged to the budget rather than only to its own ceiling.
fn budgeted(path: &str) -> bool {
    skill_unit(path).is_none()
}

/// The baseline as the budget sees it: entries outside a skill, and the budget line.
fn session(recorded: &Baseline) -> Baseline {
    Baseline {
        entries: recorded
            .entries
            .iter()
            .filter(|entry| budgeted(&entry.path))
            .cloned()
            .collect(),
        budget: recorded.budget.clone(),
        raise_files: recorded.raise_files.clone(),
    }
}

/// What the guard asks for when a context file is over its ceiling.
pub const REMEDY: &str = "A context file over its ceiling is a cost every session pays before it \
                          reads any code. The fix is the one PR #279 applied to CLAUDE.md: keep \
                          every operative rule, state each once, and move the reasoning out — to \
                          docs/agentic-development.md for the working rules, or to a \
                          references/ file beside the skill for detail that only some runs need. \
                          A skill's references/ are read on demand, so a dimension or a step that \
                          most reviews waive costs nothing until it is in scope. Raising a \
                          ceiling on purpose is still allowed: write a new file in \
                          crates/guards/context-baseline.d/ named for the branch, `<path> +N` \
                          with a comment saying why. A file \
                          that shrank needs no argument — `cargo run -p quantick-guards -- \
                          --tighten` writes the new number.";

/// What the guard asks for when the recorded total is over budget.
pub const BUDGET_REMEDY: &str = "The context budget is what every session's instructions weigh \
                                 whichever skill runs: every recorded ceiling outside the skill \
                                 directories, plus the measured bytes of every such file too \
                                 small to need one. A skill is charged to its own ceiling \
                                 instead, because it loads only when invoked. Both halves are deliberate. \
                                 Individually signed raises cannot say whether the instructions \
                                 are getting cheaper — every paragraph added to a skill was \
                                 defensible on its own, which is how one reached 48 KB. And a \
                                 budget of ceilings alone would pay a branch for splitting a \
                                 large file into sub-threshold pieces, which moves the prose a \
                                 session loads not at all. So growth is pay-as-you-go: a branch \
                                 that adds weight takes comparable weight out somewhere else, and \
                                 moving prose between context files buys nothing. Raising the \
                                 budget line itself stays available and is the escape hatch on \
                                 purpose: it is one number, in one place, that a reviewer watches \
                                 move.";

/// What the guard asks for when the recorded total has fallen below budget.
pub const BUDGET_SLACK_REMEDY: &str = "The recorded ceilings now total less than the budget caps them at, which means prose left a \
     context file and the cap has not caught up. Nothing has to be argued: `cargo run -p \
     quantick-guards -- --tighten` writes the new total, and only ever downward.";

/// What the guard asks for when the baseline itself cannot be read as data.
pub const BASELINE_REMEDY: &str = "The baseline could not be read as data, so no ceiling was checked at all — this is a syntax \
     finding, not a size one. Every line in crates/guards/context-baseline.txt is blank, a `#` \
     comment, the one `!budget <count>` directive, or a `<path> <count>` pair. Fix the line the \
     finding names and the guard resumes. Until then it is not reporting a lean set of \
     instructions, it is reporting that it could not look.";

/// This guard's ratchet.
pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    threshold: THRESHOLD,
    slack: SLACK,
    budget_slack: BUDGET_SLACK,
    budget_headroom: BUDGET_HEADROOM,
    unit: "bytes of context",
    remedy: REMEDY,
    budget_remedy: BUDGET_REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// Whether a workspace-relative path is a file a session loads.
///
/// The single owner of that question, shared by the walk and [`check_file`].
pub fn tracked(relative: &str) -> bool {
    ROOT_FILES.contains(&relative)
        || (INSTRUCTION_DIRS
            .iter()
            .any(|directory| relative.starts_with(directory))
            && relative.ends_with(".md")
            && !relative.starts_with("docs/workflow/evidence/"))
}

/// What a walk of the context tree found.
pub struct Measured {
    /// Byte counts by workspace-relative path, sorted.
    pub counts: Vec<(String, usize)>,
    /// Paths that exist and could not be read at all; reported, never skipped.
    pub unreadable: Vec<String>,
    /// Directory prefixes the walk could not list, with a trailing slash.
    ///
    /// Kept apart from [`Measured::unreadable`] so entries inside an unlistable directory
    /// are not reported stale (the remedy would delete a live ceiling, which
    /// [`Policy::against`] exists to refuse).
    pub blind: Vec<String>,
}

impl Measured {
    /// Whether the walk saw this path at all: measured, unreadable, or inside an
    /// unlistable directory. A present-but-unreadable file is not gone.
    fn seen(&self, path: &str) -> bool {
        self.counts.iter().any(|(scanned, _)| scanned == path)
            || self.unreadable.iter().any(|line| {
                line.starts_with(&format!("  {path}: "))
                    || (path.ends_with('/') && line.starts_with(&format!("  {path}")))
            })
            || self.blind.iter().any(|dir| path.starts_with(dir.as_str()))
    }
}

/// Add one file's size to the measurement, or the reason it could not be taken.
fn weigh(path: &Path, relative: String, found: &mut Measured) {
    match fs::metadata(path) {
        Ok(meta) => found.counts.push((relative, meta.len() as usize)),
        Err(e) => found
            .unreadable
            .push(format!("  {relative}: could not be read: {e}")),
    }
}

/// Every `.md` under a skills directory, recursively, so `references/` are weighed with `SKILL.md`.
fn walk(dir: &Path, root: &Path, found: &mut Measured) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        // An unlistable directory is reported, not treated as clean.
        Err(e) => {
            let relative = relative_to(root, dir);
            found
                .unreadable
                .push(format!("  {relative}/: directory could not be listed: {e}"));
            found.blind.push(format!("{relative}/"));
            return;
        }
    };
    for entry in entries {
        let path = match entry {
            Ok(entry) => entry.path(),
            // An unnamed error is recorded by marking the directory blind.
            Err(e) => {
                let relative = relative_to(root, dir);
                found
                    .unreadable
                    .push(format!("  {relative}/: entry unreadable: {e}"));
                found.blind.push(format!("{relative}/"));
                continue;
            }
        };
        if relative_to(root, &path) == "docs/workflow/evidence" {
            continue;
        }
        if path.is_dir() {
            walk(&path, root, found);
            continue;
        }
        let relative = relative_to(root, &path);
        if tracked(&relative) {
            weigh(&path, relative, found);
        }
    }
}

/// A path under the workspace root, with forward slashes.
fn relative_to(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// What every tracked path measures today, summed, for [`crate::report`].
///
/// An error rather than a smaller total when the walk missed anything, including an
/// instruction directory that is absent.
pub fn measured(root: &Path) -> Result<usize, ratchet::Unmeasured> {
    let mut missed: Vec<String> = INSTRUCTION_DIRS
        .iter()
        .filter(|directory| !root.join(directory).is_dir())
        .map(|directory| format!("  {directory}: not a readable directory"))
        .collect();
    let found = measure(root);
    missed.extend(found.unreadable);
    ratchet::complete_total(&found.counts, &missed)
}

/// Byte counts for every context file, sorted by path.
pub fn measure(root: &Path) -> Measured {
    let mut found = Measured {
        counts: Vec::new(),
        unreadable: Vec::new(),
        blind: Vec::new(),
    };
    for name in ROOT_FILES {
        let path = root.join(name);
        // Only a genuine absence is silent; an unreadable file is reported.
        match fs::metadata(&path) {
            Ok(meta) if meta.is_file() => found.counts.push((name.to_owned(), meta.len() as usize)),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => found
                .unreadable
                .push(format!("  {name}: could not be read: {e}")),
        }
    }
    for directory in INSTRUCTION_DIRS {
        let path = root.join(directory);
        if relative_to(root, &path) == "docs/workflow/evidence" {
            continue;
        }
        if path.is_dir() {
            walk(&path, root, &mut found);
        }
    }
    let mut units: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for (path, bytes) in found.counts.drain(..) {
        *units.entry(skill_unit(&path).unwrap_or(path)).or_default() += bytes;
    }
    found.counts = units.into_iter().collect();
    found
}

/// The bytes the scan measured in files that carry no baseline entry.
///
/// This makes the budget a cap rather than a bypass: a file split into pieces each under
/// [`THRESHOLD`] would otherwise lower the recorded total. A file with an entry is
/// excluded because its ceiling already speaks for it.
fn unrecorded(recorded: &Baseline, found: &Measured) -> usize {
    found
        .counts
        .iter()
        .filter(|(path, _)| budgeted(path) && recorded.entry(path).is_none())
        .map(|(_, bytes)| bytes)
        .sum()
}

/// Every way the baseline and the files on disk disagree, plus missing link targets.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = rations(root);
    findings.extend(links::check(root));
    findings
}

/// The edit-time question. Links are rescanned on every edit, because removing a target
/// breaks links in files the edit never touched.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let mut findings = rations_file(root, relative);
    findings.extend(links::check(root));
    findings
}

/// Every way the recorded baseline and the context files on disk disagree.
fn rations(root: &Path) -> Vec<Finding> {
    // Checked first: a missing directory measures empty and would make every entry look stale.
    for directory in INSTRUCTION_DIRS {
        let path = root.join(directory);
        if !path.is_dir() {
            return vec![Finding::new(
                format!(
                    "  {} is not a readable directory — there is nothing to measure, and every \
                     baseline entry would otherwise be reported stale",
                    path.display()
                ),
                BASELINE_REMEDY,
            )];
        }
    }
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    let found = measure(root);
    let mut violations: Vec<Finding> = found
        .unreadable
        .iter()
        // BASELINE_REMEDY, not REMEDY: a permission error is not too much prose.
        .map(|line| Finding::new(line.clone(), BASELINE_REMEDY))
        .collect();
    violations.extend(
        found
            .counts
            .iter()
            .filter_map(|(path, actual)| POLICY.verdict(recorded.entry(path), path, *actual)),
    );
    violations.extend(POLICY.budget_verdict(&session(&recorded), unrecorded(&recorded, &found)));
    violations.extend(
        recorded
            .entries
            .iter()
            .filter(|entry| !found.seen(&entry.path))
            .map(|entry| POLICY.stale(&entry.path)),
    );
    violations
}

/// The same verdict for one file, without walking the tree; the edit-time hook calls it.
fn rations_file(root: &Path, relative: &str) -> Vec<Finding> {
    // The baseline is where a raise is written, so an edit to it is checked too.
    if POLICY.owns(relative) {
        return match POLICY.baseline(root) {
            // The budget covers files with no entry, so answering it needs the scan.
            Ok(recorded) => {
                let found = measure(root);
                POLICY
                    .budget_verdict(&session(&recorded), unrecorded(&recorded, &found))
                    .into_iter()
                    .collect()
            }
            Err(problem) => vec![POLICY.unparsed(&problem)],
        };
    }
    if !tracked(relative) {
        return Vec::new();
    }
    let actual = match fs::metadata(root.join(relative)) {
        Ok(meta) => meta.len() as usize,
        Err(e) => {
            // BASELINE_REMEDY here too, matching `check`.
            return vec![Finding::new(
                format!("  {relative}: could not be read: {e}"),
                BASELINE_REMEDY,
            )];
        }
    };
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    let found = measure(root);
    // A file inside a skill is judged as its whole skill.
    let (path, actual) = match skill_unit(relative) {
        Some(unit) => {
            let bytes = found
                .counts
                .iter()
                .find(|(scanned, _)| *scanned == unit)
                .map_or(actual, |(_, bytes)| *bytes);
            (unit, bytes)
        }
        None => (relative.to_owned(), actual),
    };
    let mut findings: Vec<Finding> = POLICY
        .verdict(recorded.entry(&path), &path, actual)
        .into_iter()
        .collect();
    // The budget too: a file under the threshold has no ceiling, so only this catches it.
    findings.extend(POLICY.budget_verdict(&session(&recorded), unrecorded(&recorded, &found)));
    findings
}

/// Lower any entry whose file has shrunk past [`SLACK`].
///
/// Refuses on an incomplete scan: `--tighten` writes the budget only down, so bytes
/// the walk missed would go missing from it permanently.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    for directory in INSTRUCTION_DIRS {
        let path = root.join(directory);
        if !path.is_dir() {
            return Err(GuardError::invalid(format!(
                "{} is not a readable directory — refusing to tighten from a scan that measured \
                 nothing, which would write a budget missing agent instructions",
                path.display()
            )));
        }
    }
    let found = measure(root);
    if !found.unreadable.is_empty() {
        return Err(GuardError::invalid(format!(
            "refusing to tighten: the scan could not read {} path(s), whose bytes would go \
             missing from the total written down:\n{}",
            found.unreadable.len(),
            found.unreadable.join("\n")
        )));
    }
    let recorded = POLICY.baseline(root)?;
    // A partial but readable tree passes the checks above; an entry the scan did not find
    // means a deleted file or the wrong tree, so no number is written.
    let missing: Vec<&str> = recorded
        .entries
        .iter()
        .map(|entry| entry.path.as_str())
        .filter(|path| !found.seen(path))
        .collect();
    if !missing.is_empty() {
        return Err(GuardError::invalid(format!(
            "refusing to tighten: {} recorded file(s) were not found by the scan, so this tree is \
             not the one the baseline describes and the total written would be short by every \
             file that is missing — {}",
            missing.len(),
            missing.join(", ")
        )));
    }
    let unrecorded = unrecorded(&recorded, &found);
    POLICY.tighten_where(root, &found.counts, unrecorded, &budgeted)
}

#[cfg(test)]
#[path = "context_tests.rs"]
mod context_tests;
