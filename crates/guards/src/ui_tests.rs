//! The UI crate's test code, rationed: its total, and each file.
//!
//! An agent copies the shape it sees. `ui-egui` held 87,570 physical test
//! lines (81,794 as the total below counts them) when this guard was written,
//! mostly tests of behaviour that a
//! headless crate owns, driven through a whole app because the app is where
//! the precedent was. Every such test teaches the next session to write one
//! more, and nothing measured it: the [`size`] ban counts production lines
//! only and leaves test files out on purpose, and [`app_lines`] rations the
//! same production half. So this guard rations the other half, twice.
//!
//! # What is counted
//!
//! The test lines of every `.rs` file under `crates/ui-egui/` (`target/`
//! excluded), by exactly the split [`size`] and [`app_lines`] already use, so
//! the two numbers partition the crate:
//!
//! - a file [`size::tracked`] rejects — `tests.rs`, `*_tests.rs`, anything
//!   under a `tests/` directory — is test code whole;
//! - any other file's test lines are its lines minus [`size::production_lines`],
//!   which are the column-0 `#[cfg(test)]` items: inline `mod` bodies, the
//!   `#[cfg(test)] #[path = ..] mod x;` declarations, test-only `fn`, `use`
//!   and `impl` blocks.
//!
//! A line is a line of [`str::lines`], as [`app_lines`] counts it. The
//! per-file cap counts every test line, comments and blanks included. The
//! total leaves out the lines a split by behaviour has to add, so that moving
//! tests into more files never grows it: blank lines, `use` statements (every
//! line of a multi-line use tree), `mod x;` declarations, and the
//! `#[path = ..]` and `#[cfg(test)]` attribute lines that sit on them.
//! Comments still count. So the total is not literally the physical
//! complement of [`app_lines`]; the *set* of test lines it draws from is.
//!
//! # Two ratchets
//!
//! **`ui-test-lines`** caps the counted sum, as the `crates/ui-egui` entry of
//! [`LINES_BASELINE`], the way [`app_lines`] caps the production half: over the
//! ceiling fails, more than [`SLACK`] below it asks for `--tighten`, which
//! writes a cut fragment for the branch and never raises anything. A pure
//! split leaves it unchanged or lower, because the header lines it adds to
//! each new file (`use super::*;`, a `mod` line) are not counted; new tests
//! are growth, paid by moving or deleting a ui-egui test the owner crate
//! already covers. The delta check in [`crate::delta`] holds a branch to
//! the same number against its merge base, so a signed fragment that lifts it
//! is flagged in CI like every other raise.
//!
//! **`ui-test-files`** caps each file at [`FILE_CAP`] test lines, the shared
//! ratchet's per-file mechanism with a stricter cap: the files over it when
//! the guard was written are signed exceptions in [`FILES_BASELINE`] at their
//! counts that day, under a `!budget` that sums them. A file with no entry over
//! the cap fails; a file over its entry fails; an entry may only fall.
//!
//! # A split, step by step
//!
//! A split by behaviour lands as one moves-only change: the big file is
//! deleted or left as a short `mod.rs` that declares its pieces, and every
//! piece is a new file under [`FILE_CAP`]. The new files need no entry. The old
//! file's entry now describes a file that is gone or under the cap, and the
//! check reports it as a cleanup finding naming `--tighten` — which fails the
//! run, as every cleanup does, so the entry cannot linger and finance a later
//! file's growth. This guard's [`tighten`] drops such an entry outright: it
//! writes `<path> -<ceiling>` and the matching `!budget` cut into the branch's
//! own fragment in [`FILES_BASELINE`]'s `.d/` directory, a new file no other
//! branch touches. The splitting change runs `--tighten`,
//! commits that fragment, and is green.
//!
//! # Beside the size ban
//!
//! The two never see the same line. [`size`] caps a file's production lines at
//! [`size::THRESHOLD`] and does not track test files at all; this caps test
//! lines at [`FILE_CAP`]. A file over both reports once in each guard, about
//! two disjoint halves, with each remedy about its own half.

use std::fs;
use std::path::Path;

use crate::error::GuardError;
use crate::ratchet::{self, Baseline, Policy, Unmeasured};
use crate::{Finding, app_lines, size};

/// The recorded total and its budget.
pub const LINES_BASELINE: &str = crate::guard_manifest::MANIFEST_FILE;

/// The signed per-file exceptions and their budget.
pub const FILES_BASELINE: &str = crate::guard_manifest::MANIFEST_FILE;

/// The one entry of [`LINES_BASELINE`]: the UI crate.
pub const ENTRY: &str = "crates/ui-egui";

/// The tree measured. The trailing slash keeps a sibling such as a future
/// `crates/ui-egui-core` out of the count.
const SOURCE: &str = "crates/ui-egui/";

/// Test lines above which a ui-egui file needs a signed exception.
pub const FILE_CAP: usize = 1_000;

/// How far below a ceiling a measurement may sit before `--tighten` is asked
/// for: the [`app_lines`] number, for its reason.
pub const SLACK: usize = app_lines::SLACK;

/// How far below the per-file budget the signed total may sit: wider than
/// [`SLACK`] because it tracks every entry at once, so ordinary tightening
/// moves it, and a budget rewritten on every split gets deleted.
pub const FILES_BUDGET_SLACK: usize = 500;

/// What the guard asks for when the total grew.
pub const LINES_REMEDY: &str = "ui-egui's test code grew past its recorded ceiling. A test of \
    behaviour belongs in the headless crate that owns the behaviour (session, workspace, paper, \
    shell-runtime, ui-model, ...), where it needs no window: move it there, or delete a ui-egui \
    test the owner crate already covers, until the total is back under the ceiling. Splitting a \
    file by behaviour moves lines without removing any. A total that fell needs no argument: \
    `cargo run -p quantick-guards -- --tighten` writes the new number.";

/// What the guard asks for when a test file is over the cap or its exception.
pub const FILES_REMEDY: &str = "A ui-egui test file is over the 1,000-line cap, or over its \
    signed exception. Split it by behaviour into files under the cap, each named for the \
    behaviour it tests, or move its behaviour tests to the headless owner crate (session, \
    workspace, paper, shell-runtime, ui-model, ...). A file that shrank, was split or was \
    deleted needs no argument: `cargo run -p quantick-guards -- --tighten` lowers its exception, \
    or drops it once the file is under the cap or gone.";

/// What the guard asks for when a budget sits far above what it caps.
pub const BUDGET_SLACK_REMEDY: &str = "The recorded ceilings fell and the !budget has not caught \
    up. Nothing has to be argued: `cargo run -p quantick-guards -- --tighten` writes the new \
    total, and only ever downward.";

/// What the guard asks for when a baseline cannot be read as data.
pub const BASELINE_REMEDY: &str = "A ui-egui test baseline (crates/guards/ui-test-lines-baseline.txt \
    or crates/guards/ui-test-files-baseline.txt) could not be read as data, so no ceiling was \
    checked. Every line is blank, a `#` comment, the one `!budget <count>` directive, or \
    `<path> <count>`; the lines baseline holds the one `crates/ui-egui` entry. Fix the line the \
    finding names.";

/// What the guard asks for when the crate could not be measured whole.
pub const UNMEASURED_REMEDY: &str = "The test lines of crates/ui-egui could not be counted: a \
    path under it could not be listed, read or decoded. Fix the path the finding names. Until \
    then the guard is not reporting a clean tree; it is reporting that it could not look.";

/// The total's ratchet.
pub const LINES_POLICY: Policy = Policy {
    baseline_file: LINES_BASELINE,
    section: "ui-test-lines",
    // Zero: the one entry is always required.
    threshold: 0,
    slack: SLACK,
    // One entry, so the budget moves exactly when the entry does.
    budget_slack: SLACK,
    budget_headroom: 0,
    unit: "test lines",
    remedy: LINES_REMEDY,
    budget_remedy: LINES_REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// The per-file ratchet.
pub const FILES_POLICY: Policy = Policy {
    baseline_file: FILES_BASELINE,
    section: "ui-test-files",
    threshold: FILE_CAP,
    slack: SLACK,
    budget_slack: FILES_BUDGET_SLACK,
    // Zero: the budget sums signed exceptions.
    budget_headroom: 0,
    unit: "test lines",
    remedy: FILES_REMEDY,
    budget_remedy: FILES_REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// One file's test lines, both ways.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TestLines {
    /// Every line [`size`] treats as test code: what the per-file cap counts.
    pub physical: usize,
    /// Those lines minus the structural ones (see the module docs): what the
    /// total counts.
    pub counted: usize,
}

/// The test lines of one file at a workspace-relative path: the lines
/// [`size::production_flags`] marks as not production, or every line of a
/// file [`size::tracked`] rejects.
pub fn test_lines(relative: &str, source: &str) -> TestLines {
    let flags = if size::tracked(relative) {
        size::production_flags(source)
    } else {
        vec![false; source.lines().count()]
    };
    let mut lines = TestLines {
        physical: 0,
        counted: 0,
    };
    let mut in_use = false;
    for (line, production) in source.lines().zip(flags) {
        let code = line.split("//").next().unwrap_or("").trim();
        let structural = if in_use || is_use(code) {
            in_use = !code.contains(';');
            true
        } else {
            line.trim().is_empty()
                || code == "#[cfg(test)]"
                || code.starts_with("#[path")
                || (unscoped(code).starts_with("mod ") && code.ends_with(';'))
        };
        if !production {
            lines.physical += 1;
            lines.counted += usize::from(!structural);
        }
    }
    lines
}

/// Whether a trimmed line opens a `use` statement, at any visibility.
fn is_use(code: &str) -> bool {
    unscoped(code).starts_with("use ")
}

/// A trimmed line without its leading `pub` or `pub(..)`.
fn unscoped(code: &str) -> &str {
    if let Some(rest) = code.strip_prefix("pub(") {
        return rest
            .split_once(')')
            .map_or(rest, |(_, item)| item.trim_start());
    }
    code.strip_prefix("pub ").map_or(code, str::trim_start)
}

/// Test lines of every `.rs` file under [`SOURCE`], sorted by path, files
/// with none included. An error naming everything the walk could not
/// measure, never a shorter list.
pub fn measure_lines(root: &Path) -> Result<Vec<(String, TestLines)>, Unmeasured> {
    let mut counts = Vec::new();
    let mut missed = Vec::new();
    let dir = root.join(SOURCE);
    if !dir.is_dir() {
        missed.push(format!("  {SOURCE}: not a readable directory"));
    } else {
        walk(&dir, root, &mut counts, &mut missed);
    }
    if !missed.is_empty() {
        return Err(Unmeasured { missed });
    }
    counts.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(counts)
}

fn walk(dir: &Path, root: &Path, counts: &mut Vec<(String, TestLines)>, missed: &mut Vec<String>) {
    let relative = |path: &Path| {
        path.strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            missed.push(format!(
                "  {}/: directory could not be listed: {e}",
                relative(dir)
            ));
            return;
        }
    };
    for entry in entries {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(e) => {
                missed.push(format!(
                    "  {}/: directory could not be listed: {e}",
                    relative(dir)
                ));
                continue;
            }
        };
        let name = relative(&path);
        if path.is_dir() {
            if path.file_name().and_then(|n| n.to_str()) != Some("target") {
                walk(&path, root, counts, missed);
            }
            continue;
        }
        if !name.ends_with(".rs") {
            continue;
        }
        match fs::read(&path).map(String::from_utf8) {
            Ok(Ok(source)) => {
                let lines = test_lines(&name, &source);
                counts.push((name, lines));
            }
            Ok(Err(_)) => missed.push(format!("  {name}: does not decode as UTF-8")),
            Err(e) => missed.push(format!("  {name}: could not be read: {e}")),
        }
    }
}

/// Physical test lines of every `.rs` file under [`SOURCE`], sorted by path:
/// what the per-file cap judges.
pub fn measure(root: &Path) -> Result<Vec<(String, usize)>, Unmeasured> {
    measure_lines(root).map(|files| {
        files
            .into_iter()
            .map(|(path, lines)| (path, lines.physical))
            .collect()
    })
}

/// The rationed total: the counted test lines under [`SOURCE`].
pub fn measured(root: &Path) -> Result<usize, Unmeasured> {
    measure_lines(root).map(|files| files.iter().map(|(_, lines)| lines.counted).sum())
}

/// What the per-file ratchet tracks today: the files over [`FILE_CAP`].
pub fn over_cap(root: &Path) -> Result<Vec<(String, usize)>, Unmeasured> {
    measure(root).map(|counts| {
        counts
            .into_iter()
            .filter(|(_, count)| *count > FILE_CAP)
            .collect()
    })
}

/// The test lines of the files over [`FILE_CAP`], summed: the number beside
/// [`FILES_POLICY`]'s budget in `--report`.
pub fn measured_over_cap(root: &Path) -> Result<usize, Unmeasured> {
    over_cap(root).map(|counts| ratchet::total(&counts))
}

/// Both ratchets against the tree.
pub fn check(root: &Path) -> Vec<Finding> {
    let files = match measure_lines(root) {
        Ok(files) => files,
        Err(unmeasured) => return vec![Finding::new(format!("  {unmeasured}"), UNMEASURED_REMEDY)],
    };
    let total = files.iter().map(|(_, lines)| lines.counted).sum();
    let counts: Vec<(String, usize)> = files
        .into_iter()
        .map(|(path, lines)| (path, lines.physical))
        .collect();
    let mut findings = match LINES_POLICY.baseline(root) {
        Ok(recorded) => lines_findings(&recorded, total),
        Err(problem) => vec![LINES_POLICY.unparsed(&problem)],
    };
    match FILES_POLICY.baseline(root) {
        Ok(recorded) => findings.extend(files_findings(&recorded, &counts)),
        Err(problem) => findings.push(FILES_POLICY.unparsed(&problem)),
    }
    findings
}

fn lines_findings(recorded: &Baseline, total: usize) -> Vec<Finding> {
    if recorded.entry(ENTRY).is_none() {
        return vec![Finding::new(
            format!(
                "  {LINES_BASELINE}: no `{ENTRY}` entry — the measured total is {total}, and \
                 nothing caps it"
            ),
            BASELINE_REMEDY,
        )];
    }
    LINES_POLICY.against(recorded, &[(ENTRY.to_owned(), total)], 0, &|path| {
        path == ENTRY
    })
}

/// Each file against the cap or its exception, every exception whose file is
/// gone or under the cap, and the budget.
fn files_findings(recorded: &Baseline, counts: &[(String, usize)]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (path, actual) in counts {
        match recorded.entry(path) {
            Some(entry) if *actual <= FILE_CAP => findings.push(
                Finding::new(
                    format!(
                        "  {path}: {actual} test lines, under the {FILE_CAP}-line cap — good \
                         news, its exception of {} is no longer needed; `--tighten` drops it",
                        entry.ceiling
                    ),
                    FILES_REMEDY,
                )
                .cleanup(),
            ),
            Some(entry) => findings.extend(FILES_POLICY.verdict(Some(entry), path, *actual)),
            None if *actual > FILE_CAP => findings.push(Finding::new(
                format!(
                    "  {path}: {actual} test lines, over the {FILE_CAP}-line cap for a ui-egui \
                     test file"
                ),
                FILES_REMEDY,
            )),
            None => {}
        }
    }
    for entry in &recorded.entries {
        if !counts.iter().any(|(path, _)| *path == entry.path) {
            findings.push(
                Finding::new(
                    format!(
                        "  {}: a signed exception for a file that is gone — good news; \
                         `--tighten` drops it",
                        entry.path
                    ),
                    FILES_REMEDY,
                )
                .cleanup(),
            );
        }
    }
    findings.extend(FILES_POLICY.budget_verdict(recorded, 0));
    findings
}

/// The edit-time question: a write to any `.rs` file under the crate, or to
/// either baseline or its fragments, asks the whole question.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    let in_scope = (relative.starts_with(SOURCE)
        && relative.ends_with(".rs")
        && !relative.split('/').any(|part| part == "target"))
        || LINES_POLICY.owns(relative)
        || FILES_POLICY.owns(relative);
    if in_scope { check(root) } else { Vec::new() }
}

/// Lower the total's entry, and its budget, once the total has fallen more
/// than [`SLACK`] below. Refused when the crate could not be measured whole.
pub fn tighten_lines(root: &Path) -> Result<Vec<String>, GuardError> {
    let total =
        measured(root).map_err(|unmeasured| GuardError::unmeasured("ui-test-lines", unmeasured))?;
    LINES_POLICY.tighten(root, &[(ENTRY.to_owned(), total)], 0)
}

/// Lower each exception whose file shrank more than [`SLACK`], drop each whose
/// file is gone or under [`FILE_CAP`], and bring the budget down with them —
/// only ever down. Refused when the crate could not be measured whole, since a
/// file the walk missed would read as gone.
pub fn tighten_files(root: &Path) -> Result<Vec<String>, GuardError> {
    let counts =
        measure(root).map_err(|unmeasured| GuardError::unmeasured("ui-test-files", unmeasured))?;
    let recorded = FILES_POLICY.baseline(root)?;
    let mut applied = Vec::new();
    let mut cuts = Vec::new();
    let mut kept = 0;
    for entry in &recorded.entries {
        let actual = counts
            .iter()
            .find(|(path, _)| *path == entry.path)
            .map(|(_, count)| *count);
        let lowered = match actual {
            None => Some(0),
            Some(actual) if actual <= FILE_CAP => Some(0),
            Some(actual) if entry.ceiling.saturating_sub(actual) > SLACK => Some(actual),
            Some(_) => None,
        };
        match lowered {
            Some(to) => {
                let shown = if to == 0 {
                    "dropped".to_owned()
                } else {
                    to.to_string()
                };
                applied.push(format!("  {}: {} -> {shown}", entry.path, entry.ceiling));
                cuts.push(format!("{} -{}", entry.path, entry.ceiling - to));
                kept += to;
            }
            None => kept += entry.ceiling,
        }
    }
    if let Some(budget) = &recorded.budget
        && budget.allowed.saturating_sub(kept) > FILES_POLICY.budget_slack
    {
        applied.push(format!(
            "  {}: {} -> {kept}",
            ratchet::BUDGET_DIRECTIVE,
            budget.allowed
        ));
        cuts.push(format!(
            "{} -{}",
            ratchet::BUDGET_DIRECTIVE,
            budget.allowed - kept
        ));
    }
    FILES_POLICY.write_cuts(root, &cuts)?;
    Ok(applied)
}

#[cfg(test)]
#[path = "ui_tests_tests.rs"]
mod ui_tests_tests;
