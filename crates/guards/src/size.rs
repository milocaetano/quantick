//! The size of the trunk: no production file passes 1,500 lines.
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
//! # A ban, not a ratchet
//!
//! It began as a ratchet: one signed ceiling per large file and a `!budget`
//! capping their sum, so a raise had to be paid for by an extraction. Campaign
//! #367 drained every entry and the budget to zero, and a zero budget with no
//! entry is a ban that still advertised a raise path. So the raise path went:
//! no production file passes [`THRESHOLD`], and the only fix is the one the
//! failure asks for, a module behind a port.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::ratchet;

/// Production lines a file may hold. Above it a file is absorbing a crate,
/// and no baseline signs an exception.
pub const THRESHOLD: usize = 1_500;

/// What the guard asks for when a file passes [`THRESHOLD`].
pub const REMEDY: &str = "A production file passed 1,500 lines: a capability docked by editing the \
                          trunk instead of by adding a module. Give the capability its own file \
                          and a port to dock into, as the new-extension skill describes, so the \
                          edit here is a registration line rather than a body. There is no \
                          exception list to add the file to.";

/// What the guard asks for when the tree could not be scanned whole.
pub const UNMEASURED_REMEDY: &str = "A path under crates/ could not be listed or read, so file \
                                     sizes were not checked there. Fix the path the finding names. \
                                     Until then the guard is not reporting a clean tree; it is \
                                     reporting that it could not look.";

/// The one verdict, shared by the scan and the edit-time hook.
fn verdict(path: &str, lines: usize) -> Option<Finding> {
    Finding::over_cap(path, lines, THRESHOLD, "production lines", REMEDY)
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
/// [`crate::extension_boundary`], which holds a line *number* and must ask
/// whether that position is production — a question a filtered list of lines
/// cannot answer, because filtering is exactly what destroys the numbering. Splitting the flags out rather than writing the walk a second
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
    /// Tracked paths that were read but do not decode as UTF-8: seen, with
    /// no count. [`measure_under`] reports them as missed, so a ratchet over a
    /// slice never sums a smaller tree; the encoding guard says what is wrong.
    pub undecodable: Vec<String>,
    /// Directory prefixes the walk could not list, with a trailing slash, so
    /// [`measure_under`] can tell an ancestor that hid its whole prefix.
    pub blind: Vec<String>,
}

/// Every tracked `.rs` file under `crates`, as workspace-relative paths with
/// forward slashes so paths read the same on every platform.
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

/// Every tracked file over [`THRESHOLD`], and every path the walk could not read.
pub fn check(root: &Path) -> Vec<Finding> {
    let sources = root.join("crates");
    if !sources.is_dir() {
        return vec![Finding::new(
            format!(
                "  {} is not a readable directory — there is nothing to measure",
                sources.display()
            ),
            UNMEASURED_REMEDY,
        )];
    }
    let found = measure(root);
    let mut violations: Vec<Finding> = found
        .unreadable
        .iter()
        .map(|line| Finding::new(line.clone(), UNMEASURED_REMEDY))
        .collect();
    violations.extend(
        found
            .counts
            .iter()
            .filter_map(|(path, lines)| verdict(path, *lines)),
    );
    violations
}

/// The same verdict for one file, without walking the repo. This is what the
/// edit-time hook calls, so it answers in milliseconds.
///
/// A path [`tracked`] rejects reports nothing — the same silence [`check`]
/// gives it. A tracked path that cannot be read reports *that*, rather than
/// nothing: the hook prints whatever comes back, and an empty result is what
/// an author reads as an all-clear.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !tracked(relative) {
        return Vec::new();
    }
    let bytes = match fs::read(root.join(relative)) {
        Ok(bytes) => bytes,
        Err(e) => {
            return vec![Finding::new(
                format!("  {relative}: could not be read: {e}"),
                UNMEASURED_REMEDY,
            )];
        }
    };
    // Not valid UTF-8 belongs to the encoding guard, which runs beside this
    // one over the same file and words it better.
    let Ok(source) = String::from_utf8(bytes) else {
        return Vec::new();
    };
    verdict(relative, production_lines(&source))
        .into_iter()
        .collect()
}

#[cfg(test)]
#[path = "size_tests.rs"]
mod size_tests;
