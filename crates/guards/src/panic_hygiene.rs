//! Panic sites and stringly errors in production code, rationed per file.
//!
//! A library that panics on a bad input takes the trader's session down with
//! it, and a `Result<_, String>` hands its caller prose to branch on. The
//! target shape is a typed error the caller can match and a panic only where
//! an invariant genuinely cannot fail, signed with a reason. Crates already at
//! that shape deny `clippy::unwrap_used`, `clippy::expect_used` and
//! `clippy::panic` in their `lib.rs`; this ratchet keeps the rest from growing
//! while they drain.
//!
//! In every `crates/<crate>/src` production file, except the dev-only
//! [`EXEMPT_CRATES`] and a `test_support` module its parent gates behind
//! [`DEV_ONLY_GATE`] (see [`dev_only`]), it counts one unit for each:
//!
//! - `.unwrap()` and `.expect(..)` method calls;
//! - `panic!`, `unreachable!`, `todo!` and `unimplemented!` invocations;
//! - `Result<T, String>`: a `Result` whose second type argument is `String`.
//!
//! A site under a documented `#[allow(clippy::expect_used, reason = "..")]`
//! still counts: the allow is the argument for it, not a discount.
//!
//! End state: those three lints deny in `[workspace.lints.clippy]`, with
//! `clippy.toml` letting tests unwrap, expect and panic. `unwrap` is banned
//! outright; a true invariant may keep `expect` only under the `allow` above,
//! the reason written out. Never replace a fallible call with a silent default
//! (data honesty, `CLAUDE.md`): propagate a typed `Result` or keep a justified
//! `expect`. Each cleanup that brings a crate to zero adds the three denies to
//! its `lib.rs`, and the workspace table flips when the last one does.
//!
//! Production code is [`window_reach::production`]: comments and literal
//! contents blanked, test files skipped, items under a bare `#[cfg(test)]`
//! blanked. The scan is lexical, so the count is a floor: an alias
//! (`type Fallible<T> = Result<T, String>`) counts once where it is written,
//! not where it is used.
//!
//! Each file's count must stay at its own entry in [`BASELINE_FILE`], on the
//! shared [`Policy`], with the slack at zero: a count that falls is a finding
//! until `--tighten` writes the new ceiling.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;
use crate::ratchet::{Policy, Unmeasured, complete_total};
use crate::size;
use crate::type_size::lex;
use crate::window_reach::{self, skip_space, words};

/// One ceiling per file and the budget over them.
pub const BASELINE_FILE: &str = "crates/guards/panic-hygiene-baseline.txt";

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

/// The method calls that panic on `None` or `Err`.
const PANICKING_METHODS: [&str; 2] = ["unwrap", "expect"];

/// The macros that panic unconditionally.
const PANIC_MACROS: [&str; 4] = ["panic", "unreachable", "todo", "unimplemented"];

/// What the guard asks for when a file gains a panic site or a string error.
pub const REMEDY: &str = "A production file gained an `.unwrap()`, `.expect(..)`, `panic!`-family \
    macro or `Result<_, String>` past its signed ceiling. Return a typed error the caller can \
    match (an enum with `Display` and `std::error::Error`, as \
    crates/engine/src/bar_registry/parameters.rs does with BarConfigurationError), or handle the \
    `None`/`Err` where it arises. A genuine invariant is spelled once, in a small helper under \
    `#[allow(clippy::expect_used, reason = \"..\")]`, and called. A deliberate raise is a new file \
    in crates/guards/panic-hygiene-baseline.d/ named for the branch, `<path> +N` and \
    `!budget +N` with a comment saying why, never an edit to the baseline. A count that fell \
    needs no argument: `cargo run -p quantick-guards -- --tighten` writes the new ceiling.";

/// What the guard asks for when the budget sits above the ceilings.
pub const BUDGET_SLACK_REMEDY: &str = "The panic-hygiene ceilings fell and the !budget has not \
    caught up. Nothing has to be argued: `cargo run -p quantick-guards -- --tighten` writes the \
    new total, and only ever downward.";

/// What the guard asks for when the baseline itself cannot be read as data.
pub const BASELINE_REMEDY: &str = "crates/guards/panic-hygiene-baseline.txt could not be read as \
    data, so panic sites were not checked. Every line is blank, a `#` comment, the one \
    `!budget <count>` directive, or `<path> <count>`. Fix the line the finding names.";

/// What the guard asks for when the tree could not be scanned whole.
pub const UNMEASURED_REMEDY: &str = "Panic sites could not be counted: a path under crates/ \
    could not be listed, read or decoded. Fix the path the finding names. Until then the guard \
    is not reporting a clean tree; it is reporting that it could not look.";

/// This guard's ratchet: the shared mechanism, with this guard's wording.
pub const POLICY: Policy = Policy {
    baseline_file: BASELINE_FILE,
    // Zero: a file with no entry may not panic or return a string error.
    threshold: 0,
    // Zero both ways: a site removed and then restored is a precedent.
    slack: 0,
    budget_slack: 0,
    budget_headroom: 0,
    unit: "panic sites and string errors",
    remedy: REMEDY,
    budget_remedy: REMEDY,
    budget_slack_remedy: BUDGET_SLACK_REMEDY,
    baseline_remedy: BASELINE_REMEDY,
};

/// Whether a workspace-relative path is a file this guard counts: production
/// code under a crate's `src/`, outside the exempt crates and dev-only modules.
fn counted(root: &Path, relative: &str) -> bool {
    let mut parts = relative.split('/');
    let (Some("crates"), Some(krate), Some("src")) = (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    !EXEMPT_CRATES.contains(&krate)
        && size::tracked(relative)
        && !lex::is_test_file(relative)
        && !dev_only(root, relative)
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

/// The panic sites and string errors in one file's production view.
pub fn sites_of(source: &str) -> usize {
    let text = window_reach::production(source);
    let text = text.as_slice();
    let std_self = implements_for_std_result(text);
    let methods: usize = PANICKING_METHODS
        .iter()
        .map(|name| {
            words(text, name)
                .filter(|at| method_call(text, *at, name, std_self))
                .count()
        })
        .sum();
    let macros: usize = PANIC_MACROS
        .iter()
        .map(|name| {
            words(text, name)
                .filter(|at| text.get(skip_space(text, at + name.len())) == Some(&b'!'))
                .count()
        })
        .sum();
    let errors = words(text, "Result")
        .filter(|at| string_error(text, *at))
        .count();
    methods + macros + errors
}

/// Whether `name` at `at` is called as a method: `.unwrap()` with nothing
/// between the parentheses, or `.expect(`.
fn method_call(text: &[u8], at: usize, name: &str, std_self: bool) -> bool {
    let before = text[..at]
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map(|i| text[i]);
    if before != Some(b'.') {
        return false;
    }
    if name == "expect" && !std_self && receiver_is_self(text, at) {
        return false;
    }
    let open = skip_space(text, at + name.len());
    if text.get(open) != Some(&b'(') {
        return false;
    }
    name != "unwrap" || text.get(skip_space(text, open + 1)) == Some(&b')')
}

/// Whether the file writes `impl .. for <type>` with `Option` or `Result`
/// anywhere in the type (`for Option<T>`, `for &Option<T>`,
/// `for std::option::Option<T>`, `for io::Result<T>`): only there can `self`
/// be a std `Option` or `Result`. Counting is the safe side, so a `for` loop
/// that names one only turns the exemption off.
fn implements_for_std_result(text: &[u8]) -> bool {
    words(text, "for").any(|at| {
        let rest = &text[at + 3..];
        let end = rest
            .iter()
            .position(|b| matches!(b, b'{' | b';'))
            .unwrap_or(rest.len());
        let target = &rest[..end];
        ["Option", "Result"]
            .iter()
            .any(|name| words(target, name).next().is_some())
    })
}

/// Whether the method name at `at` is called on exactly `self`, as in
/// `self.expect(&Tok::Comma)`. A type's own `expect` method is not
/// `Option::expect`: inside the crate's own impls `self` is that type, unless
/// the file implements a trait for `Option` or `Result` (see
/// [`implements_for_std_result`]). `self.field.expect(..)` and `x.expect(..)`
/// still count.
fn receiver_is_self(text: &[u8], at: usize) -> bool {
    let Some(dot) = text[..at].iter().rposition(|b| !b.is_ascii_whitespace()) else {
        return false;
    };
    let Some(end) = text[..dot].iter().rposition(|b| !b.is_ascii_whitespace()) else {
        return false;
    };
    let start = text[..=end]
        .iter()
        .rposition(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
        .map_or(0, |at| at + 1);
    let before = text[..start].iter().rposition(|b| !b.is_ascii_whitespace());
    &text[start..=end] == b"self" && before.is_none_or(|i| text[i] != b'.')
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

/// Each counted file under `crates/` with its count, sorted.
pub fn counts(root: &Path) -> Result<Vec<(String, usize)>, Unmeasured> {
    let (mut found, mut missed) = (Vec::new(), Vec::new());
    // A missing source tree is a scan that failed, never a count of zero.
    window_reach::files(root, SOURCE, &mut found, &mut missed);
    let mut counts = Vec::new();
    for path in found.into_iter().filter(|path| counted(root, path)) {
        match fs::read(root.join(&path)).map(String::from_utf8) {
            Ok(Ok(source)) => counts.push((path, sites_of(&source))),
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

/// Every panic site and string error under `crates/`, summed.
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
    if !counted(root, relative) {
        return Vec::new();
    }
    let recorded = match POLICY.baseline(root) {
        Ok(recorded) => recorded,
        Err(problem) => return vec![POLICY.unparsed(&problem)],
    };
    match fs::read(root.join(relative)).map(String::from_utf8) {
        Ok(Ok(source)) => POLICY
            .verdict(recorded.entry(relative), relative, sites_of(&source))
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
        counts(root).map_err(|unmeasured| GuardError::unmeasured("panic-hygiene", unmeasured))?;
    POLICY.tighten(root, &counts, 0)
}

#[cfg(test)]
mod tests;
