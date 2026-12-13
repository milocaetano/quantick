//! Guard that keeps agent execution evidence and goal files out of Git.
//!
//! Every goal used to leave its file behind as
//! `.claude/GOAL-archive-<slug>.md`, and every capture, log and review
//! dossier beside it under an evidence folder. By 2026-09-15 those records
//! were 31 MB of a 56 MB pack: more than half of what every clone downloads,
//! none of it read by the code, the build or the next contributor. The PR
//! that removed them also changed the skills to stop writing them, and
//! `main` merged three new archives and nine new evidence files while that
//! PR was still open. Prose did not hold the rule, so this guard does.
//!
//! The results a later reader needs stay on the PR and its linked issue:
//! the PR summary, the review findings and CI. Raw output stays in a
//! temporary directory or a CI artifact.
//!
//! # What counts
//!
//! A path is refused when Git would carry it: tracked already, or untracked
//! and not ignored, so the next `git add -A` would commit it. An ignored
//! local file is working state and passes — `.claude/GOAL.md` is where a
//! goal lives while it runs.
//!
//! # What this cannot see
//!
//! It judges paths, not content. Evidence pasted into a maintained document
//! under another name passes; that is the code review's call to make.

use std::path::Path;
use std::process::Command;

use crate::Finding;
use crate::error::GuardError;

/// Directories whose only purpose was holding execution evidence.
const EVIDENCE_DIRS: &[&str] = &[
    ".claude/evidence/",
    "docs/evidence/",
    "docs/workflow/evidence/",
];

/// Mission files: the live `GOAL.md` and every archive or source record
/// named after it, directly under `.claude/`.
const GOAL_PREFIX: &str = ".claude/GOAL";

/// The file name every per-task evidence dossier under `docs/` was given.
const DOSSIER_SUFFIX: &str = "-evidence.md";

/// Documents that carry the dossier suffix and stay, each for a reason.
///
/// The Windows authority record describes maintained tests rather than one
/// run. A new entry needs the same kind of reason; a record of one run is
/// never one.
const ALLOWED: &[&str] = &["docs/control-plane/windows-authority-evidence.md"];

/// What the guard asks for.
pub const REMEDY: &str = "Execution evidence and goal files do not belong in Git. Remove the \
                          path from the index (`git rm --cached <path>`, or `git rm` to drop it), \
                          keep raw output in a temporary directory or a CI artifact, and put the \
                          result — verdicts, numbers, artifact links — in the PR body.";

/// Whether a workspace-relative path names evidence or a goal file. The
/// single owner of that question, so the scan and the edit-time hook cannot
/// disagree about scope.
pub fn forbidden(relative: &str) -> bool {
    if ALLOWED.contains(&relative) {
        return false;
    }
    let goal_file = relative
        .strip_prefix(GOAL_PREFIX)
        .is_some_and(|rest| !rest.contains('/'));
    goal_file
        || EVIDENCE_DIRS.iter().any(|dir| relative.starts_with(dir))
        || (relative.starts_with("docs/") && relative.ends_with(DOSSIER_SUFFIX))
}

/// Run `git` in `root` and return its standard output, or why it failed.
fn git(root: &Path, args: &[&str]) -> Result<(i32, Vec<u8>), GuardError> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|e| GuardError::unrunnable("git", e))?;
    Ok((output.status.code().unwrap_or(-1), output.stdout))
}

fn finding(relative: &str) -> Finding {
    Finding::new(
        format!("{relative}: execution evidence or a goal file Git would carry"),
        REMEDY,
    )
}

/// Every tracked path, and every untracked one Git would add, that is
/// evidence. A repository Git cannot list is a finding rather than a pass:
/// a guard that goes quiet over files nobody listed reads exactly like clean.
pub fn check(root: &Path) -> Vec<Finding> {
    let listing = git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    );
    let stdout = match listing {
        Ok((0, stdout)) => stdout,
        Ok((code, _)) => {
            return vec![Finding::new(
                format!("git ls-files exited {code}: the paths Git carries could not be listed"),
                REMEDY,
            )];
        }
        Err(reason) => return vec![Finding::new(reason.to_string(), REMEDY)],
    };
    let mut paths: Vec<String> = stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .filter(|path| forbidden(path))
        .collect();
    paths.sort();
    paths.dedup();
    paths.iter().map(|path| finding(path)).collect()
}

/// The same check for one path. Git is asked only about a path already in
/// scope, so the hook stays in milliseconds for every other edit.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !forbidden(relative) {
        return Vec::new();
    }
    // `check-ignore` answers 0 for an ignored path and 1 for one Git would
    // carry; a tracked path is never reported as ignored.
    match git(root, &["check-ignore", "-q", "--", relative]) {
        Ok((0, _)) => Vec::new(),
        Ok((1, _)) => vec![finding(relative)],
        Ok((code, _)) => vec![Finding::new(
            format!("{relative}: git check-ignore exited {code}, so the path could not be judged"),
            REMEDY,
        )],
        Err(reason) => vec![Finding::new(format!("{relative}: {reason}"), REMEDY)],
    }
}

#[cfg(test)]
#[path = "evidence_tests.rs"]
mod evidence_tests;
