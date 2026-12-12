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
mod tests {
    use super::*;
    use crate::ratchet::BUDGET_DIRECTIVE;
    use crate::remedies;
    use crate::workspace_root;

    /// The test module does not count, so test code may grow without moving a
    /// ceiling. This is the whole reason the guard counts production lines
    /// rather than the file's length.
    #[test]
    fn production_lines_skips_the_test_module() {
        let source = "fn ship() {}\n\n#[cfg(test)]\nmod tests {\n    fn a() {}\n    fn b() {}\n}\n";
        assert_eq!(production_lines(source), 2);
    }

    /// The case that made the first implementation worthless: a
    /// `#[cfg(test)] use` above the production code. Stopping at it scored
    /// `control/gateway.rs` at 72 lines of 4,566, so the guard reported
    /// nothing while the file was free to grow without limit.
    #[test]
    fn production_lines_counts_past_a_cfg_test_use() {
        let source =
            "use std::fs;\n#[cfg(test)]\nuse std::io;\n\nfn ship() {}\nfn also_ships() {}\n";
        // Six lines, less the attribute and the `use` it governs.
        assert_eq!(production_lines(source), 4);
    }

    /// The same hole in its other spelling: a `#[cfg(test)]` helper *function*
    /// above the test module, which is what hid 1,250 production lines of
    /// `paper_trading.rs` behind a ceiling of 7,611.
    #[test]
    fn production_lines_counts_past_a_cfg_test_helper() {
        let source = concat!(
            "fn ship() {}\n",
            "#[cfg(test)]\n",
            "fn helper() {\n",
            "    let _ = 1;\n",
            "}\n",
            "fn ships_too() {}\n",
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    fn t() {}\n",
            "}\n",
        );
        assert_eq!(production_lines(source), 2);
    }

    /// An attribute stack above the test item must not swallow the item itself.
    #[test]
    fn production_lines_steps_over_stacked_attributes() {
        let source = concat!(
            "fn ship() {}\n",
            "#[cfg(test)]\n",
            "#[allow(clippy::pedantic)]\n",
            "mod tests {\n",
            "    fn t() {}\n",
            "}\n",
        );
        assert_eq!(production_lines(source), 1);
    }

    /// A `#[cfg(test)]` on a field or method *inside* an item is indented, and
    /// `app.rs` carries dozens of them. They govern something already inside a
    /// counted item, so only column-0 attributes are considered.
    #[test]
    fn production_lines_ignores_an_indented_cfg_test() {
        let source =
            "struct App {\n    #[cfg(test)]\n    probe: bool,\n}\n\n#[cfg(test)]\nmod tests {\n}\n";
        assert_eq!(production_lines(source), 5);
    }

    /// A file with no test module counts whole.
    ///
    /// The trailing newline is a terminator, not a line: `str::lines` yields
    /// three items here, and a baseline generated by a script that splits on
    /// `\n` instead would sit one line high on exactly the files that have no
    /// test module — a line of unearned headroom, granted quietly. That
    /// happened while this guard was being written, to `layout_wiring.rs` and
    /// `compile.rs`, and this case is what caught it.
    #[test]
    fn production_lines_counts_every_line_when_there_is_no_test_module() {
        assert_eq!(production_lines("a\nb\nc\n"), 3);
        assert_eq!(production_lines("a\nb\nc"), 3);
    }

    /// The parse the data file bought, and the two ways it could go wrong: a
    /// comment read as an entry, or a trailing comment read into the count.
    /// Over a fixture, because the real baseline no longer holds an entry to
    /// read a comment beside.
    #[test]
    fn baseline_parsing_ignores_comments() {
        let root = scratch("parse-comments", 1_600, 1_600);
        let parsed = baseline(&root).expect("the scratch baseline parses");
        let entries: Vec<(&str, usize)> = parsed
            .entries
            .iter()
            .map(|e| (e.path.as_str(), e.ceiling))
            .collect();
        assert_eq!(
            entries,
            vec![("crates/probe/src/big.rs", 1_600)],
            "a comment was read as an entry or into a count"
        );
        assert_eq!(parsed.budget.map(|b| b.allowed), Some(1_600));
    }

    /// The rule this file now states: no production file over the threshold,
    /// so no exception recorded and nothing for a budget to cap. A signed
    /// entry is still possible, but it arrives with a budget raise, and this
    /// test is where a reviewer sees the two land together.
    #[test]
    fn the_baseline_holds_no_exception_and_a_zero_budget() {
        let parsed = baseline(&workspace_root()).expect("the baseline file parses");
        let entries: Vec<&str> = parsed.entries.iter().map(|e| e.path.as_str()).collect();
        assert!(
            entries.is_empty(),
            "every production file is at or under {THRESHOLD} lines; these carry an exception: \
             {entries:?}"
        );
        assert_eq!(parsed.budget.map(|b| b.allowed), Some(0));
    }

    #[test]
    fn the_baseline_lists_no_path_twice() {
        let entries = baseline(&workspace_root())
            .expect("the baseline file parses")
            .entries;
        let mut seen: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        let before = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(
            before,
            seen.len(),
            "the baseline lists a path more than once"
        );
    }

    /// A throwaway workspace: a baseline naming one source file, and that
    /// file. See [`crate::scratch_dir`] for why the name carries a run token
    /// rather than the test's own name.
    fn scratch(test: &str, ceiling: usize, lines: usize) -> crate::scratch_dir::ScratchDir {
        let root = crate::scratch_dir::ScratchDir::new(test);
        fs::create_dir_all(root.join("crates/guards")).expect("scratch dirs are creatable");
        fs::create_dir_all(root.join("crates/probe/src")).expect("scratch dirs are creatable");
        fs::write(
            root.join(BASELINE_FILE),
            format!(
                "# an own-line comment the rewrite must not eat\n\
                 {BUDGET_DIRECTIVE} {ceiling}  # seeded at the one ceiling below\n\
                 crates/probe/src/big.rs {ceiling}  # and a trailing one, raised on purpose\n"
            ),
        )
        .expect("scratch baseline is writable");
        fs::write(root.join("crates/probe/src/big.rs"), "x\n".repeat(lines))
            .expect("scratch source is writable");
        root
    }

    /// The direction that needs no argument, applied. The ceiling comes down
    /// to the size the file actually is, and the comment above it survives —
    /// the rewrite works line by line precisely so the rationale a reviewer
    /// left behind is not the price of a tightening.
    #[test]
    fn tighten_lowers_a_ceiling_and_leaves_the_baseline_alone() {
        let root = scratch("tighten-lowers", 5_000, 100);
        let before = fs::read_to_string(root.join(BASELINE_FILE)).expect("baseline is readable");
        let applied = tighten(&root).expect("the scratch baseline parses");

        assert_eq!(
            applied.len(),
            2,
            "the entry, and the budget that follows it down: {applied:?}"
        );
        let after = fs::read_to_string(root.join(BASELINE_FILE)).expect("baseline is readable");
        assert_eq!(
            before, after,
            "the cut is a raise file, not a baseline edit"
        );
        let recorded = baseline(&root).expect("the tightened baseline parses");
        assert_eq!(
            recorded
                .entry("crates/probe/src/big.rs")
                .map(|entry| entry.ceiling),
            Some(100),
            "the ceiling was not lowered to the measured size"
        );
        assert_eq!(
            recorded.budget.map(|budget| budget.allowed),
            Some(100),
            "the budget did not follow the ceiling down"
        );
        assert!(check(&root).is_empty(), "the scratch tree is clean after");
        let _ = fs::remove_dir_all(&root);
    }

    /// Growth is never automated. A file over its ceiling is the decision a
    /// reviewer has to be able to argue with, so `--tighten` must leave it
    /// exactly where it is rather than quietly writing the bigger number —
    /// which would hand back the invisibility the ratchet exists to remove.
    #[test]
    fn tighten_never_raises_a_ceiling() {
        let root = scratch("tighten-never-raises", 10, 100);
        let applied = tighten(&root).expect("the scratch baseline parses");

        assert!(
            applied.is_empty(),
            "growth must not be applied: {applied:?}"
        );
        let written = fs::read_to_string(root.join(BASELINE_FILE)).expect("baseline is readable");
        assert!(
            written.contains("crates/probe/src/big.rs 10"),
            "the ceiling moved: {written}"
        );
        assert_eq!(check(&root).len(), 1, "the violation is still reported");
        let _ = fs::remove_dir_all(&root);
    }

    /// The two surfaces that must never disagree. `check` walks the repo and
    /// `check_file` reads one file, and the edit-time hook trusts the second
    /// to say what the suite would have said. A file the hook calls clean
    /// while the suite calls it over its ceiling is worse than no hook: it
    /// reports an all-clear the author then acts on.
    #[test]
    fn check_file_agrees_with_the_whole_repo_scan() {
        let root = workspace_root();
        // Scanned once, outside the loop. The first draft called `check`
        // per file and took 13.7s, which would have made `cargo test -p
        // quantick-guards` slower than the thing this crate exists to speed
        // up — a test that quietly spends the win it is meant to protect.
        let whole = check(&root);
        // Every path the walk *saw*, not only the ones it could count. The
        // first version iterated `counts`, which by construction excludes the
        // files the two surfaces could actually disagree about — it proved
        // the invariant everywhere except where it had broken.
        let measured = measure(&root);
        let seen = measured
            .counts
            .iter()
            .map(|(path, _)| path.clone())
            .chain(measured.undecodable.iter().cloned());
        for path in seen {
            // Anchored on the finding's own `"  {path}: "` prefix rather than
            // matched as a substring: one tracked path being a substring of
            // another would otherwise attribute the wrong file's violation.
            let prefix = format!("  {path}: ");
            let from_scan: Vec<Finding> = whole
                .iter()
                .filter(|f| f.line.starts_with(&prefix))
                .cloned()
                .collect();
            assert_eq!(
                check_file(&root, &path),
                from_scan,
                "the single-file check and the repository scan disagree about {path}"
            );
        }
    }

    /// What the hook hands the binary is whatever path was just written, and
    /// most of them are not tracked. Each must come back silent rather than
    /// panicking on a missing file or scoring a test module. `target/` is in
    /// the list because the walker skips it, and a hook that reported a
    /// vendored source would be reporting something the suite never will.
    #[test]
    fn check_file_ignores_what_the_guard_does_not_track() {
        let root = workspace_root();
        for path in [
            "docs/README.md",
            "crates/guards/tests/guards.rs",
            "crates/ui-egui/src/toolbar/tests.rs",
            "crates/ui-egui/src/indicator_worker/fold_tests.rs",
            "crates/ui-egui/target/debug/build/probe/src/vendored.rs",
            "Cargo.toml",
        ] {
            assert!(
                check_file(&root, path).is_empty(),
                "{path} is not tracked by the size guard and must report nothing"
            );
        }
    }

    /// A tracked path the guard cannot open is not a path it has cleared.
    /// The hook prints whatever comes back and nothing else, so returning an
    /// empty list here would put an all-clear in front of an author over a
    /// file that was never read — a root or path mismatch reading exactly
    /// like a clean result.
    #[test]
    fn check_file_says_so_when_a_tracked_path_cannot_be_read() {
        let findings = check_file(&workspace_root(), "crates/ui-egui/src/does_not_exist.rs");
        assert_eq!(findings.len(), 1, "expected one finding, got {findings:?}");
        assert!(
            findings[0].line.contains("could not be read"),
            "the finding must say the file was unreadable: {findings:?}"
        );
    }

    /// A tracked file the guard cannot decode is *present*, and must never be
    /// reported as a stale baseline entry. The remedy that finding prints is
    /// "drop the stale entry", and an author who follows it deletes the
    /// ceiling, fixes the encoding, and gets the file re-added at whatever
    /// size it has since grown to — the ratchet laundering a raise through
    /// its own instructions.
    #[test]
    fn a_file_that_does_not_decode_is_not_reported_as_a_stale_entry() {
        let root = crate::scratch_dir::ScratchDir::new("undecodable");
        fs::create_dir_all(root.join("crates/guards")).expect("scratch dirs are creatable");
        fs::create_dir_all(root.join("crates/probe/src")).expect("scratch dirs are creatable");
        fs::write(
            root.join(BASELINE_FILE),
            "!budget 1600\ncrates/probe/src/big.rs 1600\n",
        )
        .expect("scratch baseline is writable");
        // Latin-1, so it is legal bytes and illegal UTF-8.
        fs::write(root.join("crates/probe/src/big.rs"), b"// caf\xe9\n")
            .expect("scratch source is writable");

        let measured = measure(&root);
        assert!(
            measured
                .undecodable
                .contains(&"crates/probe/src/big.rs".to_owned()),
            "the file should be recorded as seen-but-undecodable: {:?}",
            measured.undecodable
        );
        let findings = check(&root);
        assert!(
            !findings.iter().any(|f| f.line.contains("stale entry")),
            "an undecodable file must not be called a stale entry: {findings:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A root with no `crates/` measures as empty, and an empty measurement
    /// makes every baseline entry look stale. The guard must say what is
    /// actually wrong instead of printing eighteen findings whose remedy —
    /// delete the entries — would switch the ratchet off repo-wide.
    #[test]
    fn a_missing_sources_directory_is_named_rather_than_read_as_stale_entries() {
        let root = crate::scratch_dir::ScratchDir::new("missing-sources");
        fs::create_dir_all(root.join("crates/guards")).expect("scratch dirs are creatable");
        fs::write(
            root.join(BASELINE_FILE),
            "!budget 1600\ncrates/probe/src/big.rs 1600\n",
        )
        .expect("scratch baseline is writable");
        fs::remove_dir_all(root.join("crates")).expect("the sources directory is removable");

        let findings = check(&root);
        assert_eq!(findings.len(), 1, "expected one finding, got {findings:?}");
        assert!(
            findings[0].line.contains("nothing to measure"),
            "the finding must name the missing directory: {findings:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A throwaway workspace whose baseline names two debt files, so a raise
    /// on one can be paid for — or not — by the other. The single-entry
    /// [`scratch`] cannot express pay-as-you-go at all: with one ceiling, the
    /// total and the ceiling are the same number and every raise is a raise.
    fn scratch_pair(
        test: &str,
        first: usize,
        second: usize,
        budget: usize,
    ) -> crate::scratch_dir::ScratchDir {
        let root = crate::scratch_dir::ScratchDir::new(test);
        fs::create_dir_all(root.join("crates/guards")).expect("scratch dirs are creatable");
        fs::create_dir_all(root.join("crates/probe/src")).expect("scratch dirs are creatable");
        fs::write(
            root.join(BASELINE_FILE),
            format!(
                "{BUDGET_DIRECTIVE} {budget}\n\
                 crates/probe/src/one.rs {first}\n\
                 crates/probe/src/two.rs {second}\n"
            ),
        )
        .expect("scratch baseline is writable");
        // Each file sits exactly at its ceiling, so nothing here trips the
        // per-file verdict and the only finding a test can see is the budget's.
        fs::write(root.join("crates/probe/src/one.rs"), "x\n".repeat(first))
            .expect("scratch source is writable");
        fs::write(root.join("crates/probe/src/two.rs"), "x\n".repeat(second))
            .expect("scratch source is writable");
        root
    }

    /// The failing case the budget exists for, and the one the per-file ratchet
    /// cannot see: a ceiling raised honestly, with a comment, and nothing given
    /// back. Every individual entry is within its ceiling — before the budget,
    /// `check` had no finding to make here at all.
    #[test]
    fn a_raise_that_pays_for_nothing_is_over_budget() {
        let root = scratch_pair("budget-unpaid", 2_100, 1_600, 3_600);
        let findings = check(&root);

        assert_eq!(findings.len(), 1, "expected only the budget: {findings:?}");
        assert!(
            findings[0].line.contains("+100")
                && findings[0].line.contains("without taking any away"),
            "the finding must name the overage and the act: {findings:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// The passing case, and the whole point of the rule: the same +100 on one
    /// file, paid for by -100 on another. The debt did not move, so the guard
    /// has nothing to say — a branch that extracts as it grows is never
    /// blocked, which is what keeps this from being a freeze.
    #[test]
    fn a_raise_paid_for_by_an_extraction_is_allowed() {
        let root = scratch_pair("budget-paid", 2_100, 1_500, 3_600);
        let findings = check(&root);
        assert!(
            findings.is_empty(),
            "paying for a raise must clear the guard: {findings:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// The escape hatch, working. A branch with genuinely nothing to extract
    /// raises the budget line itself and ships — the rule bounds the debt, it
    /// does not block the work. What it costs is visibility: one number, in one
    /// place, that a reviewer watches move.
    #[test]
    fn raising_the_budget_line_is_a_way_through() {
        let root = scratch_pair("budget-raised", 2_100, 1_600, 3_700);
        let findings = check(&root);
        assert!(
            findings.is_empty(),
            "a signed raise of the budget must be allowed: {findings:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Deleting the directive must not be cheaper than obeying it. Defaulting
    /// to "no budget" would have made the guard hand out its own bypass, so the
    /// absence is a finding that names the total nothing is capping.
    #[test]
    fn a_missing_budget_is_a_finding_rather_than_no_budget() {
        let root = scratch_pair("budget-missing", 2_100, 1_600, 3_700);
        let baseline_path = root.join(BASELINE_FILE);
        let text = fs::read_to_string(&baseline_path).expect("baseline is readable");
        let without: String = text
            .lines()
            .filter(|line| !line.starts_with(BUDGET_DIRECTIVE))
            .map(|line| format!("{line}\n"))
            .collect();
        fs::write(&baseline_path, without).expect("baseline is writable");

        let findings = check(&root);
        assert_eq!(findings.len(), 1, "expected one finding: {findings:?}");
        assert!(
            findings[0].line.contains("3700") && findings[0].line.contains("nothing caps it"),
            "the finding must name the uncapped total: {findings:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Two budgets is not a harmless duplicate. Whichever one loses is a cap
    /// somebody wrote and nothing enforces, and the file gives no hint which —
    /// so the parse refuses rather than picking.
    #[test]
    fn a_second_budget_directive_is_refused() {
        let root = scratch_pair("budget-twice", 2_100, 1_600, 3_700);
        let baseline_path = root.join(BASELINE_FILE);
        let text = fs::read_to_string(&baseline_path).expect("baseline is readable");
        fs::write(&baseline_path, format!("{text}{BUDGET_DIRECTIVE} 99999\n"))
            .expect("baseline is writable");

        let findings = check(&root);
        assert_eq!(findings.len(), 1, "expected one finding: {findings:?}");
        assert!(
            findings[0].line.contains("a second"),
            "the parse must refuse a duplicate: {findings:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// The sharpest failure this mechanism could have had. `--tighten` is the
    /// command the guard's own remedy tells an author to reach for, so if it
    /// also raised the budget, the recommended fix would sign the raise a
    /// person was supposed to sign. It must leave an over-budget baseline
    /// exactly as it found it.
    #[test]
    fn tighten_never_raises_the_budget() {
        let root = scratch_pair("budget-tighten-up", 2_100, 1_600, 3_600);
        let applied = tighten(&root).expect("the scratch baseline parses");

        assert!(applied.is_empty(), "nothing was under slack: {applied:?}");
        let written = fs::read_to_string(root.join(BASELINE_FILE)).expect("baseline is readable");
        assert!(
            written.contains(&format!("{BUDGET_DIRECTIVE} 3600")),
            "the budget moved to cover the overage: {written}"
        );
        assert_eq!(
            check(&root).len(),
            1,
            "the branch is still over budget after --tighten"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A stale entry still spends its ceiling. Refunding it into the budget the
    /// moment its file stops being scanned would let a deleted file finance the
    /// next raise — the same laundering the stale-entry remedy already avoids.
    #[test]
    fn a_stale_entry_still_spends_its_ceiling() {
        let root = scratch_pair("budget-stale", 2_100, 1_600, 3_700);
        fs::remove_file(root.join("crates/probe/src/two.rs")).expect("the source is removable");

        let applied = tighten(&root).expect("the scratch baseline parses");
        assert!(applied.is_empty(), "nothing was under slack: {applied:?}");
        let written = fs::read_to_string(root.join(BASELINE_FILE)).expect("baseline is readable");
        assert!(
            written.contains(&format!("{BUDGET_DIRECTIVE} 3700")),
            "the vanished file's ceiling was refunded into the budget: {written}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// The same invariant as `check_file_agrees_with_the_whole_repo_scan`, for
    /// the one path that scan cannot reach. It iterates the files `measure`
    /// walked, and the baseline is not a source file — so the surface the
    /// edit-time hook now answers with was the only one in the guard with no
    /// agreement test behind it.
    ///
    /// Asserted over a tree that is genuinely over budget, because agreement on
    /// two empty lists proves nothing: the failure worth catching is the hook
    /// calling a raise clean while the suite calls it a violation, and only a
    /// tree with a violation in it can catch that.
    #[test]
    fn check_file_agrees_with_the_scan_about_the_baseline() {
        let root = scratch_pair("budget-agree", 2_100, 1_600, 3_600);
        let prefix = format!("  {BASELINE_FILE}:");
        let from_scan: Vec<Finding> = check(&root)
            .into_iter()
            .filter(|f| f.line.starts_with(&prefix))
            .collect();

        assert_eq!(from_scan.len(), 1, "the scratch tree is over budget");
        assert_eq!(
            check_file(&root, BASELINE_FILE),
            from_scan,
            "the hook and the suite disagree about the baseline"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A baseline the hook can read but not parse must say so rather than come
    /// back silent. The hook prints what it is given and nothing else, so an
    /// empty result is what an author reads as an all-clear — the same reason
    /// `check_file` reports an unreadable source file instead of skipping it.
    #[test]
    fn check_file_says_so_when_the_baseline_does_not_parse() {
        let root = scratch_pair("budget-unparseable", 2_100, 1_600, 3_700);
        fs::write(root.join(BASELINE_FILE), "!budget not-a-number\n")
            .expect("baseline is writable");

        let findings = check_file(&root, BASELINE_FILE);
        assert_eq!(findings.len(), 1, "expected one finding: {findings:?}");
        assert!(
            findings[0].line.contains("is not a count"),
            "the finding must name the parse failure: {findings:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// The routing, asserted per class. This is the test whose absence let two
    /// misroutings ship green in the first version: the remedy was chosen by
    /// sniffing a finding's own prose for substrings, and nothing bound the
    /// classifier to the messages it was reading.
    ///
    /// A remedy is followed, so a wrong one does more damage than a vague one.
    /// Each case below is a violation an author actually hits, paired with the
    /// only instruction that helps them.
    #[test]
    fn every_class_of_finding_carries_the_remedy_that_fixes_it() {
        // Over a ceiling: carve a module.
        let over_ceiling = scratch("remedy-over-ceiling", 10, 100);
        let findings = check(&over_ceiling);
        assert_eq!(
            findings.iter().map(|f| f.remedy).collect::<Vec<_>>(),
            vec![REMEDY],
            "a file over its ceiling must be told to carve a module: {findings:?}"
        );
        let _ = fs::remove_dir_all(&over_ceiling);

        // Over budget: pay for the raise.
        let over_budget = scratch_pair("remedy-over-budget", 2_100, 1_600, 3_600);
        let findings = check(&over_budget);
        assert_eq!(
            findings.iter().map(|f| f.remedy).collect::<Vec<_>>(),
            vec![BUDGET_REMEDY],
            "an unpaid raise must be told to pay for it: {findings:?}"
        );
        let _ = fs::remove_dir_all(&over_budget);

        // Under budget by more than the slack: good news, and `--tighten`
        // already knows the number. BUDGET_REMEDY would tell this author to
        // pay for a raise they never made, and never names the command.
        let under_budget = scratch_pair("remedy-under-budget", 2_100, 1_600, 5_000);
        let findings = check(&under_budget);
        assert_eq!(
            findings.iter().map(|f| f.remedy).collect::<Vec<_>>(),
            vec![BUDGET_SLACK_REMEDY],
            "a total below budget must be told to tighten: {findings:?}"
        );
        assert!(
            BUDGET_SLACK_REMEDY.contains("--tighten"),
            "the remedy for good news must name the command that applies it"
        );
        let _ = fs::remove_dir_all(&under_budget);
    }

    /// The case the substring classifier got wrong, kept as its own test
    /// because it is the one with no size finding in it at all. A one-character
    /// typo in a data file used to be answered with "give the capability its
    /// own file and a port to dock into".
    #[test]
    fn a_baseline_that_does_not_parse_gets_the_baseline_remedy() {
        let root = scratch_pair("remedy-unparseable", 2_100, 1_600, 3_700);
        fs::write(root.join(BASELINE_FILE), "!budget 61,467\n").expect("baseline is writable");

        for findings in [check(&root), check_file(&root, BASELINE_FILE)] {
            assert_eq!(findings.len(), 1, "expected one finding: {findings:?}");
            assert_eq!(
                findings[0].remedy, BASELINE_REMEDY,
                "a malformed baseline is a syntax finding, not a size one: {findings:?}"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// A run that produced two classes explains both, once each, in the order
    /// to act in. The doc comment on `remedies` promises this; nothing checked
    /// it, and the first implementation could not have delivered it for the
    /// parse case at all.
    #[test]
    fn a_mixed_run_explains_every_class_once() {
        let root = scratch_pair("remedy-mixed", 2_100, 1_600, 3_600);
        // Push one file over its own ceiling as well, so the run carries a
        // file-level finding and the budget finding together.
        fs::write(root.join("crates/probe/src/one.rs"), "x\n".repeat(2_400))
            .expect("scratch source is writable");

        let findings = check(&root);
        assert_eq!(
            remedies(&findings),
            vec![REMEDY, BUDGET_REMEDY],
            "a mixed run must explain both, file first: {findings:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A throwaway workspace with the given baseline text and one probe file
    /// of `lines` production lines, followed by a test module that must not
    /// count — so the fixture is measured the way a real source file is.
    fn scratch_with(test: &str, baseline: &str, lines: usize) -> crate::scratch_dir::ScratchDir {
        let root = crate::scratch_dir::ScratchDir::new(test);
        fs::create_dir_all(root.join("crates/guards")).expect("scratch dirs are creatable");
        fs::create_dir_all(root.join("crates/probe/src")).expect("scratch dirs are creatable");
        fs::write(root.join(BASELINE_FILE), baseline).expect("scratch baseline is writable");
        let source = format!(
            "{}\n#[cfg(test)]\nmod tests {{\n    fn t() {{}}\n}}\n",
            "x\n".repeat(lines).trim_end()
        );
        assert_eq!(
            production_lines(&source),
            lines,
            "the fixture counts as meant"
        );
        fs::write(root.join("crates/probe/src/big.rs"), source)
            .expect("scratch source is writable");
        root
    }

    /// The rule with no exception left to hide behind: one line over the
    /// threshold fails an empty baseline, in both surfaces, and is sent to
    /// carve a module rather than to raise a number.
    #[test]
    fn a_file_one_line_over_the_threshold_fails_an_empty_baseline() {
        let root = scratch_with("threshold-over", "!budget 0\n", THRESHOLD + 1);
        let findings = check(&root);
        assert_eq!(findings.len(), 1, "expected one finding: {findings:?}");
        assert!(
            findings[0]
                .line
                .starts_with("  crates/probe/src/big.rs: 1501 production lines, over the 1500"),
            "the finding names the file, its size and the threshold: {findings:?}"
        );
        assert_eq!(findings[0].remedy, REMEDY);
        assert_eq!(check_file(&root, "crates/probe/src/big.rs"), findings);
    }

    /// The boundary is inclusive: a file of exactly the threshold is inside
    /// the rule, and an empty baseline with a zero budget is a clean tree.
    #[test]
    fn a_file_at_the_threshold_passes_an_empty_baseline() {
        let root = scratch_with("threshold-at", "!budget 0\n", THRESHOLD);
        assert_eq!(check(&root), Vec::new());
        assert_eq!(check_file(&root, "crates/probe/src/big.rs"), Vec::new());
        assert_eq!(check_file(&root, BASELINE_FILE), Vec::new());
    }

    /// The one way past the threshold that stays, and why it is two edits: a
    /// signed entry alone is a raise nobody paid for, because an empty
    /// baseline's budget is 0. The older `a_raise_that_pays_for_nothing_is_
    /// over_budget` proves the same rule between two existing entries; this
    /// is the case the zero budget makes the only one.
    #[test]
    fn a_signed_exception_without_a_budget_raise_fails() {
        let root = scratch_with(
            "exception-unpaid",
            "!budget 0\ncrates/probe/src/big.rs 1501  # signed, and unpaid\n",
            THRESHOLD + 1,
        );
        let findings = check(&root);
        assert_eq!(findings.len(), 1, "expected only the budget: {findings:?}");
        assert!(
            findings[0].line.contains("+1501"),
            "the finding names the whole unpaid raise: {findings:?}"
        );
        assert_eq!(findings[0].remedy, BUDGET_REMEDY);
        assert_eq!(check_file(&root, BASELINE_FILE), findings);
    }

    /// The same exception with the budget raised by as much in the same
    /// change: allowed, because both numbers are now in front of a reviewer.
    #[test]
    fn a_signed_exception_with_its_budget_raise_passes() {
        let root = scratch_with(
            "exception-paid",
            "!budget 1501\ncrates/probe/src/big.rs 1501  # signed, budget raised with it\n",
            THRESHOLD + 1,
        );
        assert_eq!(check(&root), Vec::new());
    }

    /// A walk that could not see a file has no total to report, and the
    /// undecodable file is the quiet case: present, seen, and carrying no
    /// count, so summing the rest would print a smaller tree than there is.
    #[test]
    fn measured_is_a_failure_when_the_walk_missed_a_file() {
        let root = scratch_with("measured-undecodable", "!budget 0\n", 10);
        assert_eq!(measured(&root), Ok(10));
        fs::write(root.join("crates/probe/src/latin.rs"), b"// caf\xe9\n")
            .expect("scratch source is writable");
        let failure = measured(&root).expect_err("an undecodable file is a missed one");
        assert_eq!(
            failure.missed,
            vec!["  crates/probe/src/latin.rs: does not decode as UTF-8".to_owned()],
            "the failure names the file"
        );

        let missing = crate::scratch_dir::ScratchDir::new("measured-missing-sources");
        let failure = measured(&missing).expect_err("a missing crates/ is not zero lines");
        assert!(
            failure
                .missed
                .iter()
                .all(|line| line.starts_with("  crates/: ")),
            "{failure}"
        );
    }
}
