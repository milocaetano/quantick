//! Grep guard for source-file encoding.
//!
//! Rust sources here are UTF-8 without a BOM, and their comments and UI strings are full of `—`,
//! `·`, `×` and `§`. A tool that rewrites a file in the system codepage, such as a PowerShell
//! `Set-Content` without `-Encoding utf8`, turns each into mojibake (`â€"`, `Â·`, `Ã—`, `Â§`) and
//! may prepend a BOM. Mojibake is valid UTF-8, so nothing else in the build sees it.
//!
//! It also catches a scripted edit that joins two lines without the newline between them, welding
//! one doc comment onto the end of another: a legal comment that `rustdoc` renders as one, so the
//! second item loses its documentation.
//!
//! Every crate is scanned, because the damage is a property of the editing tool, not of the crate
//! being edited.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::walk::{self, Links, Missed};

/// Byte sequences a codepage round-trip leaves behind. Each is the UTF-8
/// encoding of a character that cannot occur in this repo's sources on its
/// own: `Â`, `Ã`, `â` and `Ð` only ever appear here as the first byte of a
/// mangled multi-byte character.
const MOJIBAKE: &[&str] = &["Â", "Ã", "â€", "âœ", "â†", "Ð"];

/// Extensions worth scanning. `.txt` covers the guard manifest and raise files under
/// `crates/guards/`, which `--tighten` writes by machine.
const SCANNED: &[&str] = &["rs", "txt"];

/// The UTF-8 byte-order mark. Legal UTF-8, but nothing in this repo carries one.
const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// The files whose non-ASCII content is the mechanism rather than prose: this one lists the mangled
/// byte sequences it hunts for, and the language guard's fixtures spell their keywords in accented
/// uppercase.
const ALLOWED: &[&str] = &[
    "crates/guards/src/encoding.rs",
    "crates/guards/src/encoding_tests.rs",
    "crates/guards/src/language.rs",
    "crates/guards/src/language_tests.rs",
];

/// Whether a workspace-relative path is one this guard reads. The single owner of that question,
/// called by the walker and by [`check_file`], so the suite and the edit-time hook cannot disagree
/// about what is in scope.
fn in_scope(relative: &str) -> bool {
    relative.starts_with("crates/")
        && !relative.split('/').any(|part| part == "target")
        && relative
            .rsplit_once('.')
            .is_some_and(|(_, ext)| SCANNED.contains(&ext))
}

/// The per-file half of the scan, shared with [`check_file`] so the
/// whole-repo run and the edit-time hook read the same file the same way.
fn inspect(root: &Path, relative: &str) -> Vec<Finding> {
    let bytes = match fs::read(root.join(relative)) {
        Ok(bytes) => bytes,
        Err(e) => return vec![Missed::unread(relative, &e).finding()],
    };
    let mut violations = Vec::new();
    if bytes.starts_with(BOM) {
        violations.push(format!("{relative}: starts with a UTF-8 BOM"));
    }
    let Ok(text) = String::from_utf8(bytes) else {
        violations.push(format!("{relative}: is not valid UTF-8"));
        return as_findings(violations);
    };
    // The exemption covers mojibake only, never the BOM or the welded-join check below.
    let exempt_from_mojibake = ALLOWED.contains(&relative);
    for (line_no, line) in text.lines().enumerate() {
        if welded_doc_comments(line) {
            violations.push(format!(
                "{relative}:{}: two doc comments welded onto one line — an edit joined them \
                 without a newline",
                line_no + 1,
            ));
        }
        // Those files hold mangled byte sequences *as data*, which is no reason to stop checking
        // them for a BOM or a welded join.
        if exempt_from_mojibake {
            continue;
        }
        for pattern in MOJIBAKE {
            if line.contains(pattern) {
                violations.push(format!(
                    "{relative}:{}: `{pattern}` — a codepage round-trip mangled this line",
                    line_no + 1,
                ));
            }
        }
    }
    as_findings(violations)
}

/// One class of violation, one remedy: every accident is fixed the same way,
/// so the mapping is a wrap rather than a decision.
fn as_findings(violations: Vec<String>) -> Vec<Finding> {
    violations
        .into_iter()
        .map(|v| Finding::new(v, REMEDY))
        .collect()
}

/// Whether `line` carries a second `///` after the first one's text.
///
/// Only *doc* comments, and only a second `///` that follows visible text on the same line. `//// `
/// is a legal comment, and a bare `///` inside a doc comment's own prose has non-space before it
/// either way, so the check reads "one comment ends and another begins", which only a bad join
/// produces.
pub fn welded_doc_comments(line: &str) -> bool {
    let trimmed = line.trim_start();
    let Some(rest) = trimmed.strip_prefix("/// ") else {
        return false;
    };
    rest.split_once("///")
        .is_some_and(|(before, _)| before.trim_end().ends_with(['.', ',', ';', ':', '—', ')']))
}

/// What the guard asks for beyond the list of violations.
pub const REMEDY: &str = "Source files were rewritten in the wrong encoding. Write them as UTF-8 \
                          without a BOM — in PowerShell, use \
                          [System.IO.File]::WriteAllBytes or an editor, never Set-Content.";

/// Every encoding accident found under `crates`.
pub fn check(root: &Path) -> Vec<Finding> {
    let listing = walk::files(
        root,
        "crates",
        Links::Follow,
        &walk::outside_target,
        &in_scope,
    );
    let mut findings: Vec<Finding> = listing.missed.iter().map(Missed::finding).collect();
    for relative in &listing.files {
        findings.extend(inspect(root, relative));
    }
    findings
}

/// The same check for one file. A path outside `crates/`, or with an
/// extension the guard does not read, reports nothing.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !in_scope(relative) || walk::absent(root, relative) {
        return Vec::new();
    }
    inspect(root, relative)
}

#[cfg(test)]
#[path = "encoding_tests.rs"]
mod encoding_tests;
