//! Inline test modules in production code, banned.
//!
//! Tests live in a sibling `<module>_tests.rs` declared `#[cfg(test)] mod
//! <module>_tests;`, so the production file stays the size of its behaviour
//! and a test edit never touches it. A file that still carries a
//! `#[cfg(test)] mod x { .. }` body is a shape to drain, and the nearest
//! precedent an agent copies. None is left, so none may come back: there is
//! no exception list.
//!
//! In every `crates/<crate>/src` file that is not a test file it counts one
//! for a `#[cfg(test)]` module declared with a body. `mod x;` (the sibling
//! file) and `#[cfg(test)]` on a function, `use` or `impl` do not count; a
//! file with two bodies still counts one, so the total is a count of files.
//! The scan is lexical over [`lex::mask`]: comments and literal contents are
//! blanked first.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::ratchet::Unmeasured;
use crate::size;
use crate::type_size::lex;
use crate::window_reach::{self, is_ident, skip_space, words};

/// The tree the modules are counted in.
const SOURCE: &str = "crates";

/// What the guard asks for when a file gains an inline test module.
pub const REMEDY: &str = "A production file declares a `#[cfg(test)] mod x { .. }` body, and none \
    may. Put the tests in a sibling `<module>_tests.rs` declared `#[cfg(test)] mod <module>_tests;` \
    and keep `use super::*` in it. There is no exception list to add the file to.";

/// The one verdict, shared by the scan and the edit-time hook.
fn verdict(path: &str, count: usize) -> Option<Finding> {
    Finding::over_cap(path, count, 0, "inline test modules", REMEDY)
}

/// What the guard asks for when the tree could not be scanned whole.
pub const UNMEASURED_REMEDY: &str = "Inline test modules could not be counted: a path under \
    crates/ could not be listed, read or decoded. Fix the path the finding names. Until then the \
    guard is not reporting a clean tree; it is reporting that it could not look.";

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

/// Every counted file over the ban.
pub fn check(root: &Path) -> Vec<Finding> {
    match counts(root) {
        Ok(counts) => counts
            .iter()
            .filter_map(|(path, count)| verdict(path, *count))
            .collect(),
        Err(unmeasured) => vec![Finding::new(format!("  {unmeasured}"), UNMEASURED_REMEDY)],
    }
}

/// The edit-time question: one counted file against the ban.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !counted(relative) {
        return Vec::new();
    }
    match fs::read(root.join(relative)).map(String::from_utf8) {
        Ok(Ok(source)) => verdict(relative, bodies_in(&source)).into_iter().collect(),
        // A deleted file holds nothing.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        _ => vec![Finding::new(
            format!("  {relative}: could not be read as UTF-8"),
            UNMEASURED_REMEDY,
        )],
    }
}

#[cfg(test)]
mod tests;
