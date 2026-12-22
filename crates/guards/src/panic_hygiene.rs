//! Stringly errors and inline test modules in production code, banned, in
//! one lexical pass.
//!
//! A `Result<_, String>` hands its caller prose to branch on; the target shape
//! is a typed error the caller can match. Clippy has no lint for it, so this
//! guard refuses every one; the files drained to zero, so no exception list
//! remains. Panics are no
//! longer counted here: `unwrap_used`, `expect_used`, `panic` and `unreachable`
//! deny in `[workspace.lints.clippy]`, with `clippy.toml` letting tests use
//! them. A true invariant keeps one under `#[expect(.., reason = "..")]`.
//!
//! In every `crates/<crate>/src` production file, except the dev-only
//! [`EXEMPT_CRATES`] and a `test_support` module its parent gates behind
//! [`DEV_ONLY_GATE`] (see [`dev_only`]), it counts one unit for each
//! `Result<T, String>`: a `Result` whose second type argument is `String`.
//!
//! Production code is [`lex::production`]: comments and literal
//! contents blanked, test files skipped, items under a bare `#[cfg(test)]`
//! blanked. The scan is lexical, so the count is a floor: an alias
//! (`type Fallible<T> = Result<T, String>`) counts once where it is written,
//! not where it is used.
//!
//! The same pass bans inline test modules in every `crates/<crate>/src` file
//! that is not a test file, the exempt crates and dev-only modules included.
//! Tests live in a sibling `<module>_tests.rs` declared `#[cfg(test)] mod
//! <module>_tests;`, so the production file stays the size of its behaviour
//! and a test edit never touches it. A `#[cfg(test)] mod x { .. }` body is the
//! nearest precedent an agent copies; none is left, so none may come back.
//! `mod x;` and `#[cfg(test)]` on a function, `use` or `impl` do not count; a
//! file with two bodies counts one. That scan is over [`lex::mask`], since
//! [`lex::production`] blanks the very modules it looks for.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::lex;
use crate::lex::{is_ident, skip_space, words};
use crate::ratchet::Unmeasured;
use crate::size;
use crate::walk::{self, Links, Missed};

/// The tree the sites are counted in.
const SOURCE: &str = "crates";

/// Crates that only tests link: a panic there is how a helper fails a test.
pub const EXEMPT_CRATES: [&str; 1] = ["test-support"];

/// The module that holds a crate's test helpers for other crates' tests.
const DEV_ONLY_MODULE: &str = "test_support";

/// The gate, whitespace removed, that keeps a [`DEV_ONLY_MODULE`] out of every
/// production build: the crate's own tests and the `test-support` feature that
/// only `[dev-dependencies]` turn on. A panic there fails a test, like `assert!`.
pub const DEV_ONLY_GATE: &str = "#[cfg(any(test,feature=\"test-support\"))]";

/// What the guard asks for when a file gains a string error.
pub const REMEDY: &str = "A production file returns a `Result<_, String>`, and none may. Return a \
    typed error the caller can match (an enum with `Display` and `std::error::Error`, as \
    crates/engine/src/bar_registry/parameters.rs does with BarConfigurationError). There is no \
    exception list to add the file to.";

/// What the guard asks for when a file gains an inline test module.
pub const TEST_MODULE_REMEDY: &str = "A production file declares a `#[cfg(test)] mod x { .. }` \
    body, and none may. Put the tests in a sibling `<module>_tests.rs` declared `#[cfg(test)] \
    mod <module>_tests;` and keep `use super::*` in it. There is no exception list to add the \
    file to.";

/// What the guard asks for when the tree could not be scanned whole.
pub const UNMEASURED_REMEDY: &str = "String errors and inline test modules could not be counted: \
    a path under crates/ could not be listed, read or decoded. Fix the path the finding names. \
    Until then the guard is not reporting a clean tree; it is reporting that it could not look.";

/// Both verdicts on one file, shared by the scan and the edit-time hook.
fn findings_of(root: &Path, path: &str, source: &str) -> Vec<Finding> {
    let errors = if counted(root, path) {
        sites_of(source)
    } else {
        0
    };
    let errors = Finding::over_cap(path, errors, 0, "string errors", REMEDY);
    let modules = Finding::over_cap(
        path,
        bodies_in(source),
        0,
        "inline test modules",
        TEST_MODULE_REMEDY,
    );
    errors.into_iter().chain(modules).collect()
}

/// Whether a workspace-relative path is production code under a crate's
/// `src/`: what the inline test module ban scans.
fn scanned(relative: &str) -> bool {
    let mut parts = relative.split('/');
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some("crates"), Some(_), Some("src"))
    ) && size::tracked(relative)
        && !lex::is_test_file(relative)
}

/// Whether a scanned file's string errors count: outside the exempt crates
/// and dev-only modules.
fn counted(root: &Path, relative: &str) -> bool {
    let krate = relative.split('/').nth(1).unwrap_or_default();
    scanned(relative) && !EXEMPT_CRATES.contains(&krate) && !dev_only(root, relative)
}

/// Whether the path lies in a [`DEV_ONLY_MODULE`] (`test_support.rs` or under
/// `test_support/`) whose parent module file declares it right under
/// [`DEV_ONLY_GATE`]. The gate is read, never assumed from the name: the same
/// module declared without it, or one the parent cannot be found for (a
/// `#[path]` module), still counts.
fn dev_only(root: &Path, relative: &str) -> bool {
    let parts: Vec<&str> = relative.split('/').collect();
    let Some(at) = parts
        .iter()
        .skip(3)
        .position(|part| part.strip_suffix(".rs").unwrap_or(part) == DEV_ONLY_MODULE)
        .map(|at| at + 3)
    else {
        return false;
    };
    let dir = parts[..at].join("/");
    let parents = if at == 3 {
        [format!("{dir}/lib.rs"), format!("{dir}/main.rs")]
    } else {
        [format!("{dir}.rs"), format!("{dir}/mod.rs")]
    };
    parents.iter().any(|parent| {
        fs::read_to_string(root.join(parent)).is_ok_and(|source| declares_gated(&source))
    })
}

/// Whether `source` declares `mod test_support;` (any visibility) with
/// [`DEV_ONLY_GATE`] among the attribute lines directly above it. Line-based
/// on the raw text, because the masked view blanks the feature's name.
fn declares_gated(source: &str) -> bool {
    let declaration = format!("mod{DEV_ONLY_MODULE};");
    let mut gated = false;
    for line in source.lines() {
        let line: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        if line == DEV_ONLY_GATE {
            gated = true;
            continue;
        }
        if line.starts_with("#[") || line.starts_with("///") {
            continue;
        }
        let declared = line
            .strip_suffix(declaration.as_str())
            .is_some_and(|visibility| visibility.is_empty() || visibility.starts_with("pub"));
        if gated && declared {
            return true;
        }
        gated = false;
    }
    false
}

/// The `Result<_, String>` types in one file's production view.
pub fn sites_of(source: &str) -> usize {
    let text = lex::production(source);
    let text = text.as_slice();
    words(text, "Result")
        .filter(|at| string_error(text, *at))
        .count()
}

/// Whether the `Result` at `at` takes two type arguments and the second is
/// `String`.
fn string_error(text: &[u8], at: usize) -> bool {
    let open = skip_space(text, at + "Result".len());
    if text.get(open) != Some(&b'<') {
        return false;
    }
    let mut depth = 0usize;
    let mut last_comma = None;
    for index in open..text.len() {
        match text[index] {
            b'<' | b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            // The `>` of a `->` inside a function type closes nothing.
            b'>' if index > 0 && text[index - 1] == b'-' => {}
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    return last_comma.is_some_and(|comma: usize| {
                        let arg = String::from_utf8_lossy(&text[comma + 1..index]);
                        let arg = arg.trim();
                        arg == "String" || arg == "std::string::String"
                    });
                }
            }
            b',' if depth == 1 => last_comma = Some(index),
            // A statement or body ends before the generics closed: a
            // comparison (`Result < x`), not a type.
            b';' | b'{' | b'}' => return false,
            _ => {}
        }
    }
    false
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
            let Some(close) = lex::closing(text, at) else {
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

/// Every scanned file under `crates/` over either ban.
pub fn check(root: &Path) -> Vec<Finding> {
    // A missing source tree is a scan that failed, never a count of zero.
    let listing = walk::files(root, SOURCE, Links::Follow, &walk::outside_tests, &scanned);
    let mut missed: Vec<String> = listing.missed.iter().map(Missed::line).collect();
    let mut findings = Vec::new();
    for path in listing.files {
        match fs::read(root.join(&path)).map(String::from_utf8) {
            Ok(Ok(source)) => findings.extend(findings_of(root, &path, &source)),
            Ok(Err(_)) => missed.push(format!("  {path}: does not decode as UTF-8")),
            Err(e) => missed.push(format!("  {path}: could not be read: {e}")),
        }
    }
    if missed.is_empty() {
        findings
    } else {
        let unmeasured = Unmeasured { missed };
        vec![Finding::new(format!("  {unmeasured}"), UNMEASURED_REMEDY)]
    }
}

/// The edit-time question: one scanned file against both bans.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !scanned(relative) {
        return Vec::new();
    }
    match fs::read(root.join(relative)).map(String::from_utf8) {
        Ok(Ok(source)) => findings_of(root, relative, &source),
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
