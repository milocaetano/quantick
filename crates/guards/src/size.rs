//! Ratchet guard for the size of the trunk.
//!
//! `CLAUDE.md`'s docking rule asks whether a new capability can dock as a new
//! file plus one registration line, and recent features answered yes
//! honestly — `pointer_compass.rs` really is a new file. `app.rs` still grew
//! from 108 lines to over 36,000 in the five weeks after it was created,
//! monotonically, never once shrinking. The review measures the leaf and
//! never the trunk: nothing asks *where the registration lines accumulate*.
//! They accumulate in `QuantickApp` and in its constructor, because a
//! capability with no port is docked by hand — a field, an init, a draw call,
//! a hotkey — and every one of those four edits lands in the same file.
//!
//! Nothing else in the repo can see that. fmt, clippy, build and the whole
//! suite stay green while one file absorbs a crate, exactly as they stay
//! green through a Portuguese comment ([`crate::language`]) or a codepage
//! round-trip ([`crate::encoding`]). So the rule is enforced the same way
//! those are: mechanically, because a rule that lives only in a skill's
//! judgement drifts. `CLAUDE.md` already says as much about worktrees —
//! "enforced by hooks, not by memory".
//!
//! # What is measured, and what is deliberately not
//!
//! **Production lines only** — everything before a file's test module. Two
//! thirds of `app.rs` is `#[cfg(test)]`, and the review asks for exactly
//! that. A guard counting total lines would fire on a well-tested change and
//! teach the author to write fewer tests, which is worse than the disease.
//! Test code may grow without limit, and files under `tests/` are not tracked
//! at all, for the same reason.
//!
//! Keeping unit tests beside the code is the Rust convention, not an accident
//! of this repo: a child module sees its parent's private items, so a test in
//! the same file reaches a private function without widening its visibility,
//! and `#[cfg(test)]` compiles the whole module out of the shipped binary.
//! The convention assumes files stay navigable, which is the assumption this
//! guard restores. When a surface moves out to its own module, its tests move
//! with it — one extraction, both halves.
//!
//! # The ratchet has teeth in both directions
//!
//! A tracked file may not grow past its recorded ceiling, and may not sit far
//! *below* it either: slack left unclaimed is only headroom for the next
//! feature to refill silently, which is how the debt was run up the first
//! time. Shrinking a file is therefore expected to tighten its entry in the
//! same commit — and because that direction is always good news with the
//! right number already computed, [`tighten`] applies it for you.
//!
//! # Raising a ceiling is allowed — it just has to be signed
//!
//! This guard does not forbid growth; it forbids *invisible* growth. There
//! are two honest ways past a failure. The first, which the failure message
//! asks for, is to put the new code in its own module behind a port, as
//! `new-extension` describes. The second is to raise the number in
//! `size-baseline.txt` on purpose, with a comment saying why. That stays
//! legitimate: a reviewer sees a one-line diff saying "this file is allowed
//! to be bigger now" and can argue with it, which is precisely what a silent
//! +400 lines inside a 36,000-line file never let anyone do.
//!
//! Campaign #367 left the baseline with no entry and a budget of 0, so every
//! production file is at or under [`THRESHOLD`] and an exception is now two
//! edits in one change: the signed entry, and the budget raise that pays for
//! it. The mechanism below is unchanged; only its data went to zero.
//!
//! # And the total is capped, because signed raises still lose ground
//!
//! A signed raise is arguable, and it was still not enough. One branch raised
//! `app.rs` from 9,775 to 9,890 with a comment explaining why, extracted
//! nothing in return, and every check in the repository stayed green — as it
//! should have, by the rule above. Eighteen entries each raised "for this
//! branch" read as eighteen reasonable decisions and one lost trunk, and no
//! per-file rule can see that, because the question is about the sum.
//!
//! So [`BUDGET_DIRECTIVE`](crate::ratchet::BUDGET_DIRECTIVE) caps the total of
//! every recorded ceiling. Raising one now means lowering another in the same
//! change: growth is pay-as-you-go, and an extraction lowers both numbers on
//! its own. Nothing is blocked — raising the budget line is still allowed, and
//! is the escape hatch on purpose, since it is one number in one place that a
//! reviewer watches move.
//!
//! Three properties keep that hatch from becoming a bypass, and each has a
//! test. [`tighten`] follows the ceilings down and never up, or the command
//! the failure message recommends would sign the raise a person was supposed
//! to sign. A missing directive is a finding naming the uncapped total, since
//! defaulting to "no budget" would make deletion the cheapest way past. And a
//! stale entry keeps spending its ceiling, so a deleted file cannot finance
//! the next raise.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::ratchet::{self, Baseline, Policy};

/// Production lines above which a file must carry a baseline entry. Files
/// below it are not the problem this guard exists for, and tracking them
/// would turn every ordinary edit into a baseline update — the reliable way
/// to get a guard disabled.
pub const THRESHOLD: usize = 1_500;

/// How far below its ceiling a tracked file may sit before the entry must be
/// tightened. Generous enough that ordinary churn stays quiet, small enough
/// that a real extraction cannot leave room for a whole feature behind it.
pub const SLACK: usize = 200;

/// The recorded ceilings, as a workspace-relative path.
pub const BASELINE_FILE: &str = "crates/guards/size-baseline.txt";

/// How far below the budget the recorded total may sit before the budget
/// itself has to come down.
///
/// Wider than [`SLACK`] on purpose. This number tracks every entry at once, so
/// ordinary tightening moves it constantly, and a budget needing a rewrite on
/// every extraction is a budget people delete.
///
/// # What this does not bound
///
/// It is tempting to read this as all the headroom the mechanism hides, and it
/// is not. [`Baseline::recorded`] sums *ceilings*, not measured counts, so
/// every tracked file may also sit up to [`SLACK`] under its own entry without
/// moving the total at all. The real hidden headroom is therefore
/// `BUDGET_SLACK + entries × SLACK` — eighteen entries once made that about
/// 4,100 production lines rather than 500. With the baseline empty and the
/// budget at 0 it is nothing, and each exception signed in later adds back
/// its own [`SLACK`].
///
/// That is stated rather than fixed, because the alternative is worse. Summing
/// measured counts would move the budget on every ordinary edit, so a branch
/// would go over for touching a file it never grew, and the number would stop
/// meaning "what this repository has signed for". The per-file ratchet bounds
/// the per-file gap; this bounds the sum of the *permissions*. A guard whose
/// whole purpose is answering "is this getting better or worse" has no
/// business overstating its own guarantee.
pub const BUDGET_SLACK: usize = 500;

/// What the guard asks for when the recorded total is over budget. Quoted by
/// the test and the binary alike, for the same reason as [`REMEDY`].
pub const BUDGET_REMEDY: &str = "The debt budget is the sum of every recorded ceiling — the one \
                                 number that says whether this repository's largest files are \
                                 getting better or worse. Individually signed raises cannot \
                                 answer that: eighteen entries each raised `for this branch` read \
                                 as eighteen reasonable decisions and one lost repository. So \
                                 growth is pay-as-you-go. A branch needing a ceiling raised moves \
                                 comparable code out of some debt file in the same change, and \
                                 the total does not move; extract, and both numbers fall on their \
                                 own. Raising the budget line itself stays available and is the \
                                 escape hatch on purpose — it is one number, in one place, that a \
                                 reviewer watches move, which a +115 buried among eighteen \
                                 entries never was.";

/// What the guard asks for beyond the list of violations, quoted by both the
/// test and the binary so a reader sees the same instruction either way.
pub const REMEDY: &str = "A file over its ceiling means a capability docked by editing the trunk \
                          instead of by adding a module. The fix asked for is the one in the \
                          new-extension skill: give the capability its own file and a port to \
                          dock into, so the edit here is a registration line rather than a body. \
                          An exception on purpose is still allowed — write a new file in \
                          crates/guards/size-baseline.d/ named for the branch, `<path> +N` and \
                          `!budget +N` with a comment saying why, so a \
                          reviewer argues with a visible decision instead of missing an \
                          invisible one. A \
                          file that shrank needs no argument at all: `cargo run -p \
                          quantick-guards -- --tighten` writes the new number.";

/// What the guard asks for when the recorded total has fallen *below* its
/// budget. Good news with the number already computed, so it is one command
/// rather than an argument — the same shape as the per-file tightening, and
/// deliberately not [`BUDGET_REMEDY`], which would tell an author to pay for a
/// raise they never made.
pub const BUDGET_SLACK_REMEDY: &str = "The recorded ceilings now total less than the budget caps \
                                       them at, which means code left a debt file and the cap has \
                                       not caught up. Nothing has to be argued: `cargo run -p \
                                       quantick-guards -- --tighten` writes the new total, and \
                                       only ever downward.";

/// What the guard asks for when the baseline itself cannot be read as data — a
/// malformed count, a duplicated directive, an unreadable file. Neither of the
/// others applies: nothing docked in the trunk and no raise was made, so both
/// would send an author to restructure code over a typo in a data file.
pub const BASELINE_REMEDY: &str = "The baseline could not be read as data, so no ceiling was \
                                   checked at all — this is a syntax finding, not a size one. \
                                   Every line in crates/guards/size-baseline.txt is blank, a `#` \
                                   comment, the one `!budget <count>` directive, or a `<path> \
                                   <count>` pair. Fix the line the finding names and the guard \
                                   resumes. Until then it is not reporting a clean repository, it \
                                   is reporting that it could not look.";

/// This guard's ratchet: the numbers and wordings above, handed to the
/// mechanism that [`context`](crate::context) shares with it.
pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    threshold: THRESHOLD,
    slack: SLACK,
    budget_slack: BUDGET_SLACK,
    // Zero: this budget sums signed permissions, and a raise is an act.
    budget_headroom: 0,
    unit: "production lines",
    remedy: REMEDY,
    budget_remedy: BUDGET_REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// The recorded ceilings and the budget, from the file [`BASELINE_FILE`]
/// names. A thin name for [`Policy::baseline`], kept because the tests below
/// read the parsed baseline directly.
fn baseline(root: &Path) -> Result<Baseline, GuardError> {
    POLICY.baseline(root)
}

/// Lines of a source file that ship in the binary: every line that is not part
/// of a top-level `#[cfg(test)]` item.
///
/// The obvious implementation — stop counting at the first `#[cfg(test)]` — was
/// written first and was wrong in a way that mattered: fifteen files in this
/// repo carry a top-level `#[cfg(test)] use`, `#[cfg(test)] const` or
/// `#[cfg(test)] fn` *above* their test module, and truncating there scored
/// `control/gateway.rs` at 72 lines of 4,566 and `drawings/mod.rs` at 221 of
/// 4,455. The guard was blind on the largest files in the repo, and one
/// `#[cfg(test)] use` at the top of `app.rs` would have switched it off there
/// too. So the count skips each such item and keeps going.
///
/// Only column-0 attributes are considered. A `#[cfg(test)]` on a field or a
/// method inside an `impl` is indented and governs something that is already
/// inside an item being counted.
///
/// Test code above the module therefore costs nothing, and production code
/// below it is counted — which is the direction a ratchet should err in.
pub fn production_lines(source: &str) -> usize {
    production_source(source).len()
}

/// The production lines themselves, in file order — the same law as
/// [`production_lines`], which is now a count of what this returns.
///
/// Split out for [`crate::cycle`], which reads `use crate::` statements and
/// must not see the ones a test module writes to reach a fixture. Two copies
/// of "where does the test code start?" would drift, and the first symptom
/// would be a cycle guard that fires on a test import — the false positive
/// that gets a guard switched off.
pub fn production_source(source: &str) -> Vec<&str> {
    source
        .lines()
        .zip(production_flags(source))
        .filter_map(|(line, production)| production.then_some(line))
        .collect()
}

/// One flag per line of `source`: true where the line ships in the binary.
///
/// The law itself, now that two callers need two views of it. This one is for
/// [`crate::blast_radius`], which holds a line *number* out of a diff and must
/// ask whether that position is production — a question a filtered list of
/// lines cannot answer, because filtering is exactly what destroys the
/// numbering. Splitting the flags out rather than writing the walk a second
/// time is the same argument [`production_source`] itself was split out under:
/// two copies of "where does the test code start?" drift, and the drift is
/// invisible until a guard fires on the wrong line.
pub fn production_flags(source: &str) -> Vec<bool> {
    let lines: Vec<&str> = source.lines().collect();
    let mut flags = vec![true; lines.len()];
    let mut index = 0;
    while index < lines.len() {
        if lines[index] != "#[cfg(test)]" {
            index += 1;
            continue;
        }
        // Step over the attribute, then any further attributes or doc lines,
        // to reach the item itself.
        flags[index] = false;
        index += 1;
        while index < lines.len()
            && (lines[index].starts_with("#[")
                || lines[index].starts_with("//")
                || lines[index].is_empty())
        {
            flags[index] = false;
            index += 1;
        }
        let Some(item) = lines.get(index) else { break };
        // A `use` or a `mod tests;` ends on its own line; everything else
        // opens a block that closes on a brace back in column 0.
        if item.ends_with(';') {
            flags[index] = false;
            index += 1;
            continue;
        }
        flags[index] = false;
        index += 1;
        while index < lines.len() && lines[index] != "}" && lines[index] != "};" {
            flags[index] = false;
            index += 1;
        }
        if index < lines.len() {
            flags[index] = false;
        }
        index += 1;
    }
    flags
}

/// Whether a workspace-relative path is one this guard tracks.
///
/// The single owner of that question, called by the walker below *and* by
/// [`check_file`], because those are the two surfaces the edit-time hook
/// trusts to say the same thing. `tests/` is out of scope because test code
/// is asked for rather than rationed; `target/` because it holds build output
/// and vendored sources, and asking an author to record a generated file in
/// the ratchet is how a guard becomes noise. The sibling guards skip
/// `target/` too — this one did not, until a review pointed at the
/// divergence.
///
/// A `tests.rs` or `*_tests.rs` file is a test module moved out of its parent
/// (`#[cfg(test)] mod tests;`). Inline, those lines were never counted; moved
/// to a sibling file they would have been, so moving tests out of a
/// production file raised the ratchet it was meant to relieve. The headless
/// guard and the cycle guard already read the `*_tests.rs` half of this.
pub fn tracked(relative: &str) -> bool {
    let file = relative.rsplit('/').next().unwrap_or(relative);
    relative.starts_with("crates/")
        && relative.ends_with(".rs")
        && file != "tests.rs"
        && !file.ends_with("_tests.rs")
        && !relative
            .split('/')
            .any(|part| part == "tests" || part == "target")
}

/// What a walk of `crates/` found.
pub struct Measured {
    /// Production-line counts by workspace-relative path, sorted.
    pub counts: Vec<(String, usize)>,
    /// Paths that exist and could not be read at all. Reported rather than
    /// skipped: a file the guard cannot open is not a file it has cleared,
    /// and silence there is indistinguishable from a clean result.
    pub unreadable: Vec<String>,
    /// Tracked paths that were read but do not decode as UTF-8. Counted as
    /// *seen* even though they carry no line count, because the alternative
    /// is worse than useless: a file missing from [`Measured::counts`] looks
    /// to the stale-entry check like a file that no longer exists, and the
    /// remedy that check prints is "drop the stale entry" — which deletes the
    /// ceiling, after which the file is re-added at whatever size it has since
    /// grown to. The ratchet would have laundered a raise through its own
    /// instructions. The encoding guard reports what is actually wrong with
    /// these; this guard only has to avoid lying about them.
    pub undecodable: Vec<String>,
    /// Directory prefixes the walk could not list, with a trailing slash.
    ///
    /// The failure message names the directory; the entries at risk name
    /// files inside it, and no substring of one is the other. Without this,
    /// an unlistable `crates/ui-egui/src/drawings/` reported every ceiling under
    /// it stale — and the stated remedy for a stale entry is to drop it,
    /// after which the file is re-added at whatever size it has grown to.
    /// [`crate::context::Measured::blind`] is the same field for the same
    /// reason.
    pub blind: Vec<String>,
}

/// Every tracked `.rs` file under `crates`, as workspace-relative paths with
/// forward slashes so baseline entries read the same on every platform.
fn scan(dir: &Path, root: &Path, found: &mut Measured) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        // A directory that cannot be listed is not a directory that came back
        // clean. The original guard panicked here; returning quietly would
        // let a permission error or a locked tree produce a green run over
        // sources nobody looked at, which is the outcome this whole family of
        // guards exists to make impossible.
        Err(e) => {
            let relative = dir
                .strip_prefix(root)
                .unwrap_or(dir)
                .to_string_lossy()
                .replace('\\', "/");
            found
                .unreadable
                .push(format!("  {relative}/: directory could not be listed: {e}"));
            found.blind.push(format!("{relative}/"));
            return;
        }
    };
    for entry in entries {
        let path = entry.expect("dir entry is readable").path();
        let relative = path
            .strip_prefix(root)
            .expect("scanned path sits under the workspace root")
            .to_string_lossy()
            .replace('\\', "/");
        if path.is_dir() {
            if matches!(
                path.file_name().and_then(|n| n.to_str()),
                Some("tests" | "target")
            ) {
                continue;
            }
            scan(&path, root, found);
            continue;
        }
        if !tracked(&relative) {
            continue;
        }
        match fs::read(&path) {
            // Not valid UTF-8 is the encoding guard's finding, not this
            // one's, and it is skipped here rather than reported twice.
            // This used to be an `.expect`, which aborted the whole process
            // on the one input the encoding guard exists for — so the guard
            // that would have explained the file never got to run.
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(source) => found.counts.push((relative, production_lines(&source))),
                Err(_) => found.undecodable.push(relative),
            },
            Err(e) => found
                .unreadable
                .push(format!("  {relative}: could not be read: {e}")),
        }
    }
}

/// What every tracked path measures today, summed, for
/// [`crate::report`]. The *how* is [`ratchet::total`]; this only names the
/// walk it sums, which is the one thing that differs per guard.
///
/// An error rather than a smaller total when the walk missed anything: an
/// unlistable directory (a missing `crates/` included), an unreadable file,
/// or one that does not decode and so carries no count.
pub fn measured(root: &Path) -> Result<usize, ratchet::Unmeasured> {
    let found = measure(root);
    let mut missed = found.unreadable;
    missed.extend(
        found
            .undecodable
            .iter()
            .map(|path| format!("  {path}: does not decode as UTF-8")),
    );
    ratchet::complete_total(&found.counts, &missed)
}

/// Production-line counts for every file under one workspace-relative
/// prefix, or everything under it the walk could not measure.
///
/// The ratchets that ration a slice of the tree — the UI-free code in `ui-egui`,
/// all of `ui-egui`, the width of every struct — share this rather than each
/// filtering [`measure`] its own way: an error rather than a smaller list
/// when anything inside the prefix, or an ancestor hiding it, could not be
/// listed, read or decoded, because a partial walk is the flattering number.
pub fn measure_under(
    root: &Path,
    prefix: &str,
) -> Result<Vec<(String, usize)>, ratchet::Unmeasured> {
    if !root.join(prefix).is_dir() {
        return Err(ratchet::Unmeasured {
            missed: vec![format!("  {prefix}: not a readable directory")],
        });
    }
    let walk = measure(root);
    // `scan` writes an unlistable directory to `unreadable` as well as to
    // `blind`, so one inside the prefix is caught here, not below.
    let mut missed: Vec<String> = walk
        .unreadable
        .iter()
        .filter(|line| line.trim_start().starts_with(prefix))
        .cloned()
        .collect();
    // An ancestor the walk could not list hides the whole prefix; its line in
    // `unreadable` names the ancestor, which the filter above cannot match.
    missed.extend(
        walk.blind
            .iter()
            .filter(|dir| prefix.starts_with(dir.as_str()) && !dir.starts_with(prefix))
            .map(|dir| format!("  {dir}: directory could not be listed")),
    );
    missed.extend(
        walk.undecodable
            .iter()
            .filter(|path| path.starts_with(prefix))
            .map(|path| format!("  {path}: does not decode as UTF-8")),
    );
    if !missed.is_empty() {
        return Err(ratchet::Unmeasured { missed });
    }
    Ok(walk
        .counts
        .into_iter()
        .filter(|(path, _)| path.starts_with(prefix))
        .collect())
}

/// Production-line counts for every scanned file, sorted by path.
pub fn measure(root: &Path) -> Measured {
    let mut found = Measured {
        counts: Vec::new(),
        unreadable: Vec::new(),
        undecodable: Vec::new(),
        blind: Vec::new(),
    };
    scan(&root.join("crates"), root, &mut found);
    found.counts.sort();
    found
}

/// Every way the recorded baseline and the files on disk disagree.
pub fn check(root: &Path) -> Vec<Finding> {
    // Checked before anything is measured, because an unreadable `crates/`
    // measures as *empty* — and an empty measurement makes every baseline
    // entry look stale. The guard would then print eighteen findings whose
    // stated remedy is to delete the entries, which is the one edit that
    // switches the ratchet off on every large file in the repo.
    let sources = root.join("crates");
    if !sources.is_dir() {
        return vec![Finding::new(
            format!(
                "  {} is not a readable directory — there is nothing to measure, and every \
                 baseline entry would otherwise be reported stale",
                sources.display()
            ),
            BASELINE_REMEDY,
        )];
    }
    let recorded = match baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    let found = measure(root);
    // The walker reports unreadable paths as bare strings. Each is a file the
    // guard could not clear, which is REMEDY territory like any other.
    let mut violations: Vec<Finding> = found
        .unreadable
        .iter()
        .map(|line| Finding::new(line.clone(), REMEDY))
        .collect();

    // `0`: this ratchet keeps the budget a pure statement of signed
    // permissions. A `.rs` file under the threshold is not a piece some
    // larger file was split into to dodge a ceiling — the module boundary is
    // load-bearing here, and `new-extension` asks for exactly that split.
    violations.extend(POLICY.against(&recorded, &found.counts, 0, &|path| {
        found.counts.iter().any(|(scanned, _)| scanned == path)
            || found.undecodable.iter().any(|scanned| scanned == path)
            || found
                .unreadable
                .iter()
                .any(|line| line.starts_with(&format!("  {path}: ")))
            || found.blind.iter().any(|dir| path.starts_with(dir.as_str()))
    }));

    violations
}

/// The same verdict for one file, without walking the repo. This is what the
/// edit-time hook calls: it reads one source file and the baseline, so it
/// answers in milliseconds rather than in the seconds a full scan takes.
///
/// A path [`tracked`] rejects reports nothing — the same silence [`check`]
/// gives it. A tracked path that cannot be read reports *that*, rather than
/// nothing: the hook prints whatever comes back, and an empty result is what
/// an author reads as an all-clear.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    // The baseline is not a source file, so [`tracked`] rejects it — but it is
    // the file a raise is actually written into, and the edit-time hook seeing
    // every `.rs` change while missing the one edit that spends the budget
    // would report the symptom and never the act. Answered from the baseline
    // alone, with no file walk.
    if POLICY.owns(relative) {
        return match baseline(root) {
            Ok(recorded) => POLICY.budget_verdict(&recorded, 0).into_iter().collect(),
            Err(problem) => vec![POLICY.unparsed(&problem)],
        };
    }
    if !tracked(relative) {
        return Vec::new();
    }
    let bytes = match fs::read(root.join(relative)) {
        Ok(bytes) => bytes,
        Err(e) => {
            return vec![Finding::new(
                format!("  {relative}: could not be read: {e}"),
                REMEDY,
            )];
        }
    };
    // Not valid UTF-8 belongs to the encoding guard, which runs beside this
    // one over the same file and words it better.
    let Ok(source) = String::from_utf8(bytes) else {
        return Vec::new();
    };
    let recorded = match baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    POLICY
        .verdict(
            recorded.entry(relative),
            relative,
            production_lines(&source),
        )
        .into_iter()
        .collect()
}

/// Apply the one direction that never needs an argument: a file that shrank
/// more than [`SLACK`] below its ceiling has its entry rewritten to the size
/// it actually is. Growth is untouched — that is the decision a human signs.
///
/// Returns one line per entry rewritten.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    POLICY.tighten(root, &measure(root).counts, 0)
}

#[cfg(test)]
#[path = "size_tests.rs"]
mod size_tests;
