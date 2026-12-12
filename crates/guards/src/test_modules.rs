//! Inline test modules in production code, rationed per file.
//!
//! Tests live in a sibling `<module>_tests.rs` declared `#[cfg(test)] mod
//! <module>_tests;`, so the production file stays the size of its behaviour
//! and a test edit never touches it. A file that still carries a
//! `#[cfg(test)] mod x { .. }` body is a shape to drain, and the nearest
//! precedent an agent copies. So each file's count may only fall, and a file
//! absent from the baseline must count zero.
//!
//! In every `crates/<crate>/src` file that is not a test file it counts one
//! for a `#[cfg(test)]` module declared with a body. `mod x;` (the sibling
//! file) and `#[cfg(test)]` on a function, `use` or `impl` do not count; a
//! file with two bodies still counts one, so the total is a count of files.
//! The scan is lexical over [`lex::mask`]: comments and literal contents are
//! blanked first.
//!
//! Each file's count must stay at its own entry in [`BASELINE_FILE`], on the
//! shared [`Policy`], with the slack at zero.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::impl_spread::lex;
use crate::ratchet::{Policy, Unmeasured, complete_total};
use crate::size;
use crate::window_reach::{self, is_ident, skip_space, words};

/// One ceiling per file and the budget over them.
pub const BASELINE_FILE: &str = "crates/guards/test-modules-baseline.txt";

/// The tree the modules are counted in.
const SOURCE: &str = "crates";

/// What the guard asks for when a file gains an inline test module.
pub const REMEDY: &str = "A production file declares a `#[cfg(test)] mod x { .. }` body past its \
    signed ceiling. Put the tests in a sibling `<module>_tests.rs` declared \
    `#[cfg(test)] mod <module>_tests;` and keep `use super::*` in it. A deliberate raise is a new \
    file in crates/guards/test-modules-baseline.d/ named for the branch, `<path> +N` and \
    `!budget +N` with a comment saying why, never an edit to the baseline. A count that fell \
    needs no argument: `cargo run -p quantick-guards -- --tighten` writes the new ceiling.";

/// What the guard asks for when the budget sits above the ceilings.
pub const BUDGET_SLACK_REMEDY: &str = "The test-modules ceilings fell and the !budget has not \
    caught up. Nothing has to be argued: `cargo run -p quantick-guards -- --tighten` writes the \
    new total, and only ever downward.";

/// What the guard asks for when the baseline itself cannot be read as data.
pub const BASELINE_REMEDY: &str = "crates/guards/test-modules-baseline.txt could not be read as \
    data, so inline test modules were not checked. Every line is blank, a `#` comment, the one \
    `!budget <count>` directive, or `<path> <count>`. Fix the line the finding names.";

/// What the guard asks for when the tree could not be scanned whole.
pub const UNMEASURED_REMEDY: &str = "Inline test modules could not be counted: a path under \
    crates/ could not be listed, read or decoded. Fix the path the finding names. Until then the \
    guard is not reporting a clean tree; it is reporting that it could not look.";

/// This guard's ratchet: the shared mechanism, with this guard's wording.
pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    // Zero: a file with no entry may not declare an inline test module.
    threshold: 0,
    slack: 0,
    budget_slack: 0,
    budget_headroom: 0,
    unit: "inline test modules",
    remedy: REMEDY,
    budget_remedy: REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// Whether a workspace-relative path is production code under a crate's
/// `src/`.
fn counted(relative: &str) -> bool {
    let mut parts = relative.split('/');
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some("crates"), Some(_), Some("src"))
    ) && size::tracked(relative)
        && !lex::is_test_file(relative)
}

/// One when the file declares a `#[cfg(test)]` module with a body, else zero.
pub fn bodies_in(source: &str) -> usize {
    let chars: Vec<char> = source.replace("\r\n", "\n").chars().collect();
    let text: Vec<u8> = lex::mask(&chars)
        .into_iter()
        .collect::<String>()
        .into_bytes();
    let mut from = 0;
    while let Some(offset) = text[from..].windows(2).position(|pair| pair == b"#[") {
        let at = from + offset;
        from = at + 2;
        let Some(end) = bracket_end(&text, at + 1) else {
            continue;
        };
        let inner: String = text[at + 2..end]
            .iter()
            .filter(|b| !b.is_ascii_whitespace())
            .map(|b| *b as char)
            .collect();
        if inner == "cfg(test)" && module_body_follows(&text, end + 1) {
            return 1;
        }
    }
    0
}

/// The `]` closing the attribute bracket opened at `open`.
fn bracket_end(text: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in text[open..].iter().enumerate() {
        match byte {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether the item at `from` is `[pub(..)] mod name {`, after any further
/// attributes.
fn module_body_follows(text: &[u8], from: usize) -> bool {
    let mut at = skip_space(text, from);
    while text[at..].starts_with(b"#[") {
        let Some(end) = bracket_end(text, at + 1) else {
            return false;
        };
        at = skip_space(text, end + 1);
    }
    if words(&text[at..], "pub").next() == Some(0) {
        at = skip_space(text, at + 3);
        if text.get(at) == Some(&b'(') {
            let Some(close) = window_reach::closing(text, at) else {
                return false;
            };
            at = skip_space(text, close + 1);
        }
    }
    if words(&text[at..], "mod").next() != Some(0) {
        return false;
    }
    at = skip_space(text, at + 3);
    let name = text[at..].iter().take_while(|b| is_ident(**b)).count();
    text.get(skip_space(text, at + name)) == Some(&b'{')
}

/// Each counted file under `crates/` with its count, sorted.
pub fn counts(root: &Path) -> Result<Vec<(String, usize)>, Unmeasured> {
    let (mut found, mut missed) = (Vec::new(), Vec::new());
    // A missing source tree is a scan that failed, never a count of zero.
    window_reach::files(root, SOURCE, &mut found, &mut missed);
    let mut counts = Vec::new();
    for path in found.into_iter().filter(|path| counted(path)) {
        match fs::read(root.join(&path)).map(String::from_utf8) {
            Ok(Ok(source)) => counts.push((path, bodies_in(&source))),
            Ok(Err(_)) => missed.push(format!("  {path}: does not decode as UTF-8")),
            Err(e) => missed.push(format!("  {path}: could not be read: {e}")),
        }
    }
    if missed.is_empty() {
        Ok(counts)
    } else {
        Err(Unmeasured { missed })
    }
}

/// Every file with an inline test module under `crates/`, summed.
pub fn measured(root: &Path) -> Result<usize, Unmeasured> {
    complete_total(&counts(root)?, &[])
}

/// Every way the tree and the recorded ceilings disagree.
pub fn check(root: &Path) -> Vec<Finding> {
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    let counts = match counts(root) {
        Ok(counts) => counts,
        Err(unmeasured) => {
            return vec![Finding::new(format!("  {unmeasured}"), UNMEASURED_REMEDY)];
        }
    };
    let seen = |path: &str| counts.iter().any(|(counted, _)| counted == path);
    POLICY.against(&recorded, &counts, 0, &seen)
}

/// The edit-time question: one counted file against its own ceiling, or the
/// whole check for an edit to the baseline or its raises.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if POLICY.owns(relative) {
        return check(root);
    }
    if !counted(relative) {
        return Vec::new();
    }
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    match fs::read(root.join(relative)).map(String::from_utf8) {
        Ok(Ok(source)) => POLICY
            .verdict(recorded.entry(relative), relative, bodies_in(&source))
            .into_iter()
            .collect(),
        // A deleted file's entry is the whole check's to call stale.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        _ => vec![Finding::new(
            format!("  {relative}: could not be read as UTF-8"),
            UNMEASURED_REMEDY,
        )],
    }
}

/// Lower each ceiling to its file's count, and the budget with them.
pub fn tighten(root: &Path) -> Result<Vec<String>, GuardError> {
    let counts =
        counts(root).map_err(|unmeasured| GuardError::unmeasured("test-modules", unmeasured))?;
    POLICY.tighten(root, &counts, 0)
}

#[cfg(test)]
mod tests;
