//! Ratchet guard for the size of the trunk: no file may quietly absorb a crate.
//!
//! Capabilities should dock as a new file plus one registration line. fmt,
//! clippy and the test suite cannot see a file growing without bound, so the
//! rule is enforced mechanically, like [`crate::language`] and
//! [`crate::encoding`].
//!
//! # What is measured
//!
//! Production lines only: everything outside `#[cfg(test)]` items. Test code
//! may grow freely, and files under `tests/` are not tracked, so the guard
//! never teaches an author to write fewer tests.
//!
//! # Both directions
//!
//! A tracked file may not grow past its recorded ceiling, and may not sit more
//! than [`SLACK`] below it: unclaimed headroom is refilled silently. A file
//! that shrank has its entry tightened in the same commit, and [`tighten`]
//! computes the number.
//!
//! # Raising a ceiling must be signed
//!
//! The guard forbids invisible growth, not growth. Either move the code into
//! its own module behind a port (`new-extension`), or raise the number in
//! `size-baseline.txt` with a comment saying why, so a reviewer sees it.
//!
//! # The total is capped
//!
//! [`BUDGET_DIRECTIVE`](crate::ratchet::BUDGET_DIRECTIVE) caps the sum of every
//! recorded ceiling, so a raise must be paid for by lowering another entry;
//! raising the budget line itself is the deliberate escape hatch. Three
//! properties keep it from becoming a bypass, each tested. [`tighten`] follows
//! ceilings down and never up. A missing directive is a finding naming the
//! uncapped total. A stale entry keeps spending its ceiling, so a deleted file
//! cannot finance a raise.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::ratchet::{self, Baseline, Policy};

/// Production lines above which a file must carry a baseline entry.
pub const THRESHOLD: usize = 1_500;

/// How far below its ceiling a tracked file may sit before the entry must be
/// tightened.
pub const SLACK: usize = 200;

/// The recorded ceilings, as a workspace-relative path.
pub const BASELINE_FILE: &str = "crates/guards/size-baseline.txt";

/// How far below the budget the recorded total may sit before the budget
/// itself has to come down. Wider than [`SLACK`] because ordinary tightening
/// moves the total constantly.
///
/// This does not bound all hidden headroom: [`Baseline::recorded`] sums
/// *ceilings*, so each tracked file may also sit up to [`SLACK`] under its own
/// entry. Summing measured counts instead would make a branch go over for
/// touching a file it never grew.
pub const BUDGET_SLACK: usize = 500;

/// What the guard asks for when the recorded total is over budget.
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

/// What the guard asks for beyond the list of violations.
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

/// What the guard asks for when the recorded total has fallen below its budget:
/// one command, not [`BUDGET_REMEDY`], which would ask for payment on a raise never made.
pub const BUDGET_SLACK_REMEDY: &str = "The recorded ceilings now total less than the budget caps \
                                       them at, which means code left a debt file and the cap has \
                                       not caught up. Nothing has to be argued: `cargo run -p \
                                       quantick-guards -- --tighten` writes the new total, and \
                                       only ever downward.";

/// What the guard asks for when the baseline cannot be read as data: a syntax
/// finding, so neither of the other remedies applies.
pub const BASELINE_REMEDY: &str = "The baseline could not be read as data, so no ceiling was \
                                   checked at all — this is a syntax finding, not a size one. \
                                   Every line in crates/guards/size-baseline.txt is blank, a `#` \
                                   comment, the one `!budget <count>` directive, or a `<path> \
                                   <count>` pair. Fix the line the finding names and the guard \
                                   resumes. Until then it is not reporting a clean repository, it \
                                   is reporting that it could not look.";

/// This guard's numbers and wordings, handed to the shared ratchet mechanism.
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

/// The recorded ceilings and the budget, from [`BASELINE_FILE`].
fn baseline(root: &Path) -> Result<Baseline, GuardError> {
    POLICY.baseline(root)
}

/// Lines of a source file that ship in the binary: every line outside a
/// top-level `#[cfg(test)]` item.
///
/// A `#[cfg(test)] use`/`const`/`fn` above the test module is skipped and
/// counting continues, so such an item cannot switch the guard off for the rest
/// of the file. Only column-0 attributes count; an indented one governs
/// something already inside a counted item.
pub fn production_lines(source: &str) -> usize {
    production_source(source).len()
}

/// The production lines themselves, in file order.
///
/// One owner of "where does the test code start?" so [`crate::cycle`] does not
/// see `use crate::` lines a test module writes.
pub fn production_source(source: &str) -> Vec<&str> {
    source
        .lines()
        .zip(production_flags(source))
        .filter_map(|(line, production)| production.then_some(line))
        .collect()
}

/// One flag per line of `source`: true where the line ships in the binary.
///
/// For callers that need a line *number* ([`crate::extension_boundary`]), which
/// a filtered list of lines cannot give.
pub fn production_flags(source: &str) -> Vec<bool> {
    let lines: Vec<&str> = source.lines().collect();
    let mut flags = vec![true; lines.len()];
    let mut index = 0;
    while index < lines.len() {
        if lines[index] != "#[cfg(test)]" {
            index += 1;
            continue;
        }
        // Step over the attribute and any further attributes or doc lines.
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
        // A `use` or `mod tests;` ends on its own line; anything else closes at column 0.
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
/// Shared by the walker and [`check_file`] so the edit-time hook and the full
/// scan agree. `tests/` and `target/` are out of scope, and so are `tests.rs`
/// and `*_tests.rs`: a test module moved out of its parent must not raise the
/// ratchet it was meant to relieve.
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
    /// Paths that exist and could not be read at all; reported, never skipped.
    pub unreadable: Vec<String>,
    /// Tracked paths that do not decode as UTF-8. Counted as seen, or the
    /// stale-entry check would call them deleted and its remedy would drop the
    /// ceiling. The encoding guard reports the real problem.
    pub undecodable: Vec<String>,
    /// Directory prefixes the walk could not list, with a trailing slash. Entries
    /// under one must not read as stale. Same field as
    /// [`crate::context::Measured::blind`].
    pub blind: Vec<String>,
}

/// Every tracked `.rs` file under `crates`, as workspace-relative forward-slash paths.
fn scan(dir: &Path, root: &Path, found: &mut Measured) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        // An unlistable directory is recorded, never read as clean.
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
            // Not valid UTF-8 is the encoding guard's finding; skipped here.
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

/// What every tracked path measures today, summed, for [`crate::report`].
///
/// An error rather than a smaller total when the walk missed anything: an
/// unlistable directory, an unreadable file, or one that does not decode.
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

/// Production-line counts for every file under one workspace-relative prefix.
///
/// An error rather than a smaller list when anything inside the prefix, or an
/// ancestor hiding it, could not be listed, read or decoded.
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
    // `scan` records an unlistable directory in `unreadable` too, so one inside the prefix is caught here.
    let mut missed: Vec<String> = walk
        .unreadable
        .iter()
        .filter(|line| line.trim_start().starts_with(prefix))
        .cloned()
        .collect();
    // An unlistable ancestor hides the whole prefix; its line names the ancestor.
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
    // Checked first: an unreadable `crates/` measures as empty, which would make every entry look stale.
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
    // Each unreadable path is a file the guard could not clear.
    let mut violations: Vec<Finding> = found
        .unreadable
        .iter()
        .map(|line| Finding::new(line.clone(), REMEDY))
        .collect();

    // `0`: a file under the threshold is not a split made to dodge a ceiling.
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

/// The same verdict for one file, without walking the repo; the edit-time hook calls it.
///
/// A path [`tracked`] rejects reports nothing. A tracked path that cannot be
/// read reports that, never an empty all-clear.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    // The baseline is not a source file, but it is where a raise is written; answered from the baseline alone.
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
    // Not valid UTF-8 belongs to the encoding guard.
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

/// Rewrite entries more than [`SLACK`] below their ceiling to their actual size.
/// Growth is untouched: that is the decision a human signs.
///
/// Returns one line per entry rewritten.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    POLICY.tighten(root, &measure(root).counts, 0)
}

#[cfg(test)]
#[path = "size_tests.rs"]
mod size_tests;
