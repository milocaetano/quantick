//! The size of the trunk: no production file passes 1,500 lines.
//!
//! `CLAUDE.md`'s docking rule asks for a new capability to be a new file plus one registration
//! line. A capability with no port is docked by hand instead, as a field, an init, a draw call and
//! a hotkey in one file, and this guard sees that file growing.
//!
//! # What is measured, and what is deliberately not
//!
//! **Production lines only**: every line outside a file's column-0 `#[cfg(test)]` items
//! ([`production_lines`]). Files under `tests/` are not tracked at all, so the guard never fires on
//! a well-tested change; [`crate::ui_test_lines`] caps the test code of `ui-egui`.
//!
//! # A ban, not a ratchet
//!
//! No production file passes [`THRESHOLD`], no baseline signs an exception, and the only fix is the
//! one the failure asks for: a module behind a port.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::lex;
use crate::ratchet;
use crate::walk::{self, Links, Missed};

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
/// Not a truncation at the first `#[cfg(test)]`: a file may carry a test-only `use`, `const` or
/// `fn` *above* its test module, so the count skips each such item and keeps going, and production
/// code below a test module is counted.
///
/// Only column-0 attributes are considered. A `#[cfg(test)]` on a field or a method inside an
/// `impl` is indented and governs something that is already inside an item being counted.
pub fn production_lines(source: &str) -> usize {
    production_source(source).len()
}

/// The production lines themselves, in file order: the same law as [`production_lines`], which
/// counts what this returns. [`crate::cycle`] reads its `use crate::` statements from it.
pub fn production_source(source: &str) -> Vec<&str> {
    source
        .lines()
        .zip(production_flags(source))
        .filter_map(|(line, production)| production.then_some(line))
        .collect()
}

/// One flag per line of `source`: true where the line ships in the binary.
///
/// The law itself, which the two views above derive from. [`crate::extension_boundary`] uses it
/// directly, because it holds a line *number* and a filtered list of lines would destroy the
/// numbering.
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
/// The single owner of that question, called by the walker below *and* by [`check_file`], so the
/// scan and the edit-time hook cannot disagree. `tests/` is out because test code is not rationed;
/// `target/` because it holds build output and vendored sources. A `tests.rs` or `*_tests.rs` file
/// is a test module moved out of its parent, and `lex::is_test_file` is that rule for every guard.
pub fn tracked(relative: &str) -> bool {
    relative.starts_with("crates/")
        && relative.ends_with(".rs")
        && !lex::is_test_file(relative)
        && !relative.split('/').any(|part| part == "target")
}

/// What a walk of `crates/` found.
pub struct Measured {
    /// Production-line counts by workspace-relative path, sorted.
    pub counts: Vec<(String, usize)>,
    /// Paths that exist and could not be read at all. Reported rather than skipped: a file the
    /// guard cannot open is not a file it has cleared.
    pub unreadable: Vec<String>,
    /// Tracked paths that were read but do not decode as UTF-8: seen, with
    /// no count. [`measure_under`] reports them as missed, so a ratchet over a
    /// slice never sums a smaller tree; the encoding guard says what is wrong.
    pub undecodable: Vec<String>,
    /// Directory prefixes the walk could not see whole, with a trailing slash, so
    /// [`measure_under`] can tell an ancestor that hid its whole prefix.
    pub blind: Vec<String>,
}

/// Production-line counts for every file under one workspace-relative
/// prefix, or everything under it the walk could not measure.
///
/// An error rather than a smaller list when anything inside the prefix, or an ancestor hiding it,
/// could not be listed, read or decoded, because a partial walk is the flattering number.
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
    // `measure` writes an unlistable directory to `unreadable` as well as to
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
            .map(|dir| format!("  {dir}: directory could not be read whole")),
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

/// Production-line counts for every tracked `.rs` file under `crates`, sorted
/// by path.
pub fn measure(root: &Path) -> Measured {
    let listing = walk::files(
        root,
        "crates",
        Links::Follow,
        &walk::outside_tests,
        &tracked,
    );
    let blind = |missed: &Missed| format!("{}/", missed.path.trim_end_matches('/'));
    let mut found = Measured {
        counts: Vec::new(),
        unreadable: listing.missed.iter().map(Missed::line).collect(),
        undecodable: Vec::new(),
        blind: listing.missed.iter().map(blind).collect(),
    };
    for relative in listing.files {
        match fs::read(root.join(&relative)).map(String::from_utf8) {
            Ok(Ok(source)) => found.counts.push((relative, production_lines(&source))),
            // Not valid UTF-8 is the encoding guard's finding, not this one's.
            Ok(Err(_)) => found.undecodable.push(relative),
            Err(e) => found.unreadable.push(Missed::unread(&relative, &e).line()),
        }
    }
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

/// The same verdict for one file, without walking the repo, for the edit-time hook.
///
/// A path [`tracked`] rejects reports nothing, as in [`check`]. A tracked path that cannot be read
/// reports *that*, because an empty result reads as an all-clear.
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
    // Not valid UTF-8 belongs to the encoding guard, which runs beside this one over the same file.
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
