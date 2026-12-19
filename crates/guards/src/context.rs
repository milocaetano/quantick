//! A ratchet for the files that are injected into an agent session.
//!
//! `CLAUDE.md` and `AGENTS.md` are session instructions; a skill's `SKILL.md`
//! is read whole the moment that skill is invoked. Those bytes are paid for on
//! every turn that follows, before a single line of the repository has been
//! looked at — and unlike the code, nothing has ever rationed them.
//!
//! The result was measurable. By the time this guard was written,
//! the architecture-review skill had reached 48 KB and the mission skill
//! 33 KB (both since retired for `implement`), so one review cycle spent
//! about 28,000 tokens on instructions before starting work. `CLAUDE.md` had gone
//! the same way and was cut by two thirds in one branch. Both were the same
//! failure the [`size`](crate::size) guard exists for, in a different file
//! extension: something valuable grows a paragraph at a time, every paragraph
//! is defensible, and nobody is looking at the total.
//!
//! So the rule is the size guard's rule, over the other tree. A context file
//! has a ceiling, growth past it must be signed in the baseline with a
//! reason, and a budget caps the whole tracked weight — every ceiling plus
//! every tracked file too small to need one, so adding weight anywhere means
//! taking comparable weight out somewhere else. That second half is what
//! stops the obvious dodge: splitting a tracked file into sub-threshold
//! pieces moves the prose a session loads not at all, and a budget of
//! ceilings alone would have called it a saving. The mechanism is
//! [`ratchet`](crate::ratchet), shared with the size guard; this module
//! contributes the scan and the numbers.
//!
//! # Skills are charged per invocation
//!
//! A skill's body is loaded only when that skill is invoked, so two skills do
//! not add up in any session that invokes one of them. Each skill directory is
//! therefore measured as one unit — its `SKILL.md` plus every reference beside
//! it, which keeps the split dodge closed inside the skill — and ratcheted
//! against its own ceiling. The budget sums only what every session pays
//! regardless of which skill runs: the root instructions, `.agents/references/`
//! and the `docs/workflow/` contracts. A new skill is then
//! a new signed ceiling when it is large, and no charge on the others.
//!
//! # Why bytes rather than lines
//!
//! Lines are what the size guard counts, and they are the wrong unit here.
//! These files are prose wrapped at 80 columns, so a line is worth whatever
//! the author's editor did, and moving a paragraph out of a table into a
//! sentence changes the line count without changing what a session pays.
//! Bytes track the cost being rationed — roughly four to a token for English
//! prose — and they cannot be gamed by reflowing.
//!
//! # What is in scope
//!
//! Exactly the files a session loads: `CLAUDE.md`, `AGENTS.md` (which
//! `CLAUDE.md` delegates the crate map to, so a cut that moves weight there
//! must still be paid for), and every `.md` under the Claude and Codex
//! instruction trees, plus the normative `docs/workflow/` contracts.
//! `docs/workflow/evidence/` holds goal records and is excluded.
//! Goal files are not in scope — a `GOAL.md` is a record
//! of one goal, read deliberately and never at start-up. Rationing it would
//! push authors to write down less of what they were asked for.
//!
//! # Links
//!
//! The same guard asks whether what a session reads resolves: [`links`]
//! fails a relative Markdown link, in the entrypoints, `.claude/skills/`,
//! `.agents/` and `docs/`, whose target file is missing.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::ratchet::{self, Baseline, Policy};

mod links;

/// Bytes above which a context file must carry a baseline entry.
///
/// About 2,500 tokens: large enough that no ordinary skill needs an entry,
/// small enough that the three files this guard was written for all do. A
/// file over it is not forbidden — it is asked to say, in the baseline, why
/// every session should pay for it.
pub const THRESHOLD: usize = 10_000;

/// How far below its ceiling a tracked file may sit before the entry must be
/// tightened. Wider than the size guard's slack in absolute terms and much
/// tighter in relative ones: editing a sentence moves a markdown file by tens
/// of bytes, and only a real cut moves it by a thousand.
pub const SLACK: usize = 1_000;

/// The recorded ceilings, as a workspace-relative path.
pub const BASELINE_FILE: &str = crate::guard_manifest::MANIFEST_FILE;

/// How far below the budget the tracked total may sit before the budget
/// itself has to come down.
///
/// It bounds one direction only. The other is [`BUDGET_HEADROOM`], and this
/// guard needs both where the size guard needs one: its budget counts
/// *measured* bytes, not permissions alone, so an ordinary sentence moves the
/// total where a `.rs` edit under its ceiling moves nothing.
pub const BUDGET_SLACK: usize = 4_000;

/// How far *over* the budget the tracked total may go before it is a finding.
///
/// Without it the baseline ships with zero tolerance upward: a one-word
/// addition anywhere under `.claude/skills/`, `CLAUDE.md` or `AGENTS.md`
/// fails `cargo test -p quantick-guards` and forces a baseline edit. That is
/// the failure [`THRESHOLD`]'s own doc comment warns about — every ordinary
/// edit becoming a baseline update is the reliable way to get a guard
/// disabled — reintroduced through the budget instead of the threshold.
///
/// Deliberately smaller than [`BUDGET_SLACK`], and deliberately not zero. A
/// paragraph is roughly 300 bytes, so this absorbs a few of them and nothing
/// like a new section; the ratchet still catches every real growth, and
/// `--tighten` pulls the number back down whenever prose leaves.
pub const BUDGET_HEADROOM: usize = 2_000;

/// The directories that carry agent instructions.
///
/// Carries its trailing slash so a prefix test is a directory test. Without
/// it, `.claude/skills-old/notes.md` starts with `.claude/skills` and would be
/// rationed as a skill — and, worse, an entry recorded for such a file would
/// never be found by [`measure`], which walks the real directory, so the
/// guard would report its own scan as a stale entry.
const INSTRUCTION_DIRS: [&str; 3] = [".claude/skills/", ".agents/", "docs/workflow/"];

/// The context files that are not skills, relative to the workspace root.
const ROOT_FILES: [&str; 2] = ["CLAUDE.md", "AGENTS.md"];

/// The directories whose children are skills, each loaded only on invocation.
const SKILL_ROOTS: [&str; 2] = [".claude/skills/", ".agents/skills/"];

/// The skill directory a path belongs to, with a trailing slash, or `None`
/// for a path outside every skill. A skill directory's own path maps to
/// itself, so a measured unit and a file inside it answer alike.
pub fn skill_unit(relative: &str) -> Option<String> {
    SKILL_ROOTS.iter().find_map(|root| {
        let rest = relative.strip_prefix(root)?;
        let (name, _) = rest.split_once('/')?;
        (!name.is_empty()).then(|| format!("{root}{name}/"))
    })
}

/// Whether a measured path is charged to the budget rather than only to its
/// own ceiling.
fn budgeted(path: &str) -> bool {
    skill_unit(path).is_none()
}

/// The baseline as the budget sees it: every entry outside a skill, and the
/// budget line itself.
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
                          crates/guards/raises/context--<branch>.txt, `<path> +N` \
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
     finding, not a size one. Every line in the [context] section of crates/guards/manifest.txt is blank, a `#` \
     comment, the one `!budget <count>` directive, or a `<path> <count>` pair. Fix the line the \
     finding names and the guard resumes. Until then it is not reporting a lean set of \
     instructions, it is reporting that it could not look.";

/// This guard's ratchet.
pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    section: "context",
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
/// The single owner of that question, called by the walk below *and* by
/// [`check_file`], because those are the two surfaces the edit-time hook
/// trusts to say the same thing.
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
    /// Paths that exist and could not be read at all. Reported rather than
    /// skipped: a file the guard cannot open is not a file it has cleared,
    /// and silence there is indistinguishable from a clean result.
    pub unreadable: Vec<String>,
    /// Directory prefixes the walk could not list, with a trailing slash.
    ///
    /// Kept apart from the message in [`Measured::unreadable`] because the
    /// two answer different questions. The message names the directory; the
    /// entries at risk name *files inside it*, and no substring of one is the
    /// other. Without this, an unlistable `.claude/skills/ui-harness/` made
    /// every ceiling under it report as a stale entry — whose stated remedy
    /// is to delete it, after which the file is re-added at whatever size it
    /// has since grown to. That is the raise laundered through the guard's
    /// own instructions that [`Policy::against`] exists to refuse.
    pub blind: Vec<String>,
}

impl Measured {
    /// Whether the walk saw this path at all — measured, present but
    /// unreadable, or inside a directory it could not look into. A file that
    /// exists but could not be read is present, not gone, and reporting its
    /// entry stale would delete a ceiling over a live file.
    fn seen(&self, path: &str) -> bool {
        self.counts.iter().any(|(scanned, _)| scanned == path)
            || self.unreadable.iter().any(|line| {
                line.starts_with(&format!("  {path}: "))
                    || (path.ends_with('/') && line.starts_with(&format!("  {path}")))
            })
            || self.blind.iter().any(|dir| path.starts_with(dir.as_str()))
    }
}

/// Add one file's size to the measurement, or the reason it could not be
/// taken.
fn weigh(path: &Path, relative: String, found: &mut Measured) {
    match fs::metadata(path) {
        Ok(meta) => found.counts.push((relative, meta.len() as usize)),
        Err(e) => found
            .unreadable
            .push(format!("  {relative}: could not be read: {e}")),
    }
}

/// Every `.md` under a skills directory, recursively, so a skill's
/// `references/` are weighed alongside its `SKILL.md`. A reference file is
/// cheap only because it is read on demand; one that grows without bound is
/// the same debt moved one directory down.
fn walk(dir: &Path, root: &Path, found: &mut Measured) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        // A directory that cannot be listed is not a directory that came back
        // clean: a permission error would otherwise produce a green run over
        // files nobody looked at, and make every baseline entry look stale.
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
            // The error carries no name, so the file it stood for cannot be
            // recorded — which is exactly the shape that made an unlistable
            // directory report every ceiling under it as stale. The directory
            // is marked blind for the same reason: a walk that lost an entry
            // has not cleared this directory, and no ceiling inside it may be
            // called gone on the strength of a scan that missed a name.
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

/// A path under the workspace root, with forward slashes so baseline entries
/// read the same on every platform.
fn relative_to(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// What every tracked path measures today, summed, for
/// [`crate::report`]. The *how* is [`ratchet::total`]; this only names the
/// walk it sums, which is the one thing that differs per guard.
///
/// An error rather than a smaller total when the walk missed anything. That
/// includes an instruction directory that is not there at all, which
/// [`measure`] skips in silence: [`check`] and [`tighten`] both refuse that
/// tree, and a report that summed it anyway would print the flattering half.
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
        // Not `is_file()`, which answers `false` for a file that exists and
        // whose metadata could not be read — the walk would then drop it
        // silently, and a dropped file is a stale entry, whose stated remedy
        // deletes a live ceiling. Only a genuine absence is silent here.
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
/// This is what makes the budget a cap rather than a bypass. Without it, a
/// tracked file split into pieces that each sit under [`THRESHOLD`] leaves
/// the recorded total *lower* while a session loads exactly as much prose —
/// and `--tighten` would then write the smaller number down as progress. The
/// branch that built this guard did that by accident: of the 49,281 bytes it
/// removed from three skills, 37,490 landed in sub-threshold `references/`
/// siblings.
///
/// A file with an entry is excluded because its ceiling already speaks for
/// it, and counting both would charge it twice.
fn unrecorded(recorded: &Baseline, found: &Measured) -> usize {
    found
        .counts
        .iter()
        .filter(|(path, _)| budgeted(path) && recorded.entry(path).is_none())
        .map(|(_, bytes)| bytes)
        .sum()
}

/// Every way the recorded baseline and the context files on disk disagree,
/// and every relative link an instruction file holds to a missing file.
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = rations(root);
    findings.extend(links::check(root));
    findings
}

/// The edit-time question. Links are rescanned on every edit, whatever the
/// file: deleting or renaming a link target breaks the links into it from
/// files the edit never touched.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let mut findings = rations_file(root, relative);
    findings.extend(links::check(root));
    findings
}

/// Every way the recorded baseline and the context files on disk disagree.
fn rations(root: &Path) -> Vec<Finding> {
    // Checked before anything is measured, because a missing skills directory
    // measures as *empty* — and an empty measurement makes every baseline
    // entry look stale, whose stated remedy is to delete it. That one edit
    // switches the ratchet off for every instruction file at once.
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
        // BASELINE_REMEDY, not REMEDY: an author who hit a permission error
        // is not an author who wrote too much prose, and `Finding`'s own doc
        // comment argues that a wrong remedy is worse than a terse one
        // because it gets followed.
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

/// The same verdict for one file, without walking the tree — what the
/// edit-time hook calls after a write.
fn rations_file(root: &Path, relative: &str) -> Vec<Finding> {
    // The baseline is not a context file, so `tracked` rejects it — but it is
    // where a raise is actually written, and a hook that saw every skill edit
    // while missing the one edit that spends the budget would report the
    // symptom and never the act.
    if POLICY.owns(relative) {
        return match POLICY.baseline(root) {
            // The budget covers files with no entry, so answering it needs the
            // scan. It is fifteen `stat` calls over known paths, not a walk
            // of the repository, and a hook that answered from the baseline
            // alone would call a split clean that the suite calls a
            // violation.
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
            // BASELINE_REMEDY here too, matching `check`. The two surfaces
            // must not attach different instructions to the same condition:
            // the author sees whichever ran, and one of them would send them
            // to cut prose over a permission error.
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
    // A file inside a skill is judged as its whole skill, the unit an
    // invocation loads and the one its ceiling is recorded for.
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
    // And the budget, which is the whole point of counting unrecorded files.
    // A file under the threshold has no ceiling to cross, so `verdict` is
    // always silent about it — and that is the ordinary edit here, not the
    // edge case. Without this the hook reports clean on exactly the write
    // that puts the tree over budget, and the author meets it minutes later
    // as a failing suite with no idea which edit did it.
    findings.extend(POLICY.budget_verdict(&session(&recorded), unrecorded(&recorded, &found)));
    findings
}

/// Lower any entry whose file has shrunk past [`SLACK`].
///
/// Refuses on an incomplete scan. `--tighten` writes the budget *down*, and
/// only down, so a file the walk could not see is one whose bytes are missing
/// from the total that gets written — permanently, and with nothing left to
/// notice it by. Pointed at a tree holding one skill instead of ten, the
/// first version wrote `!budget: 231950 -> 164886` and every honest run
/// afterwards read 67k over budget, with the remedy telling the author to
/// delete prose nobody had added. `check` already refuses the same
/// conditions; this is the surface that *writes*, so it refuses harder.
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
    // The check that actually catches a partial tree. A directory that lists
    // fine but holds three of ten skills is *readable* — the walk succeeds and
    // simply measures less — so neither test above sees it, and the budget
    // written from it is short by every file that was not there. The signal is
    // the baseline itself: an entry whose file the scan did not find means
    // either a deleted file, which is a human's decision to drop, or a tree
    // that is not the one the baseline describes. Both make this the wrong
    // moment to write a number down.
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
