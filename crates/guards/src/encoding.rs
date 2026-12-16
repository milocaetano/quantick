//! Grep guard for source-file encoding.
//!
//! Rust sources are UTF-8 without a BOM. A tool that rewrites a file in the system codepage (a PowerShell `Set-Content` without `-Encoding utf8`) turns `—`, `·`, `×` into mojibake that is still valid UTF-8, so nothing else in the repo can see it.
//!
//! The second check catches a scripted edit that joins two lines without the newline, welding one doc comment onto another so `rustdoc` renders them as one.
//!
//! # Scope
//!
//! Every crate: the round-trip is a property of the editing tool, not of the crate.

use std::fs;
use std::path::Path;

use crate::Finding;

/// Byte sequences a codepage round-trip leaves behind: `Â`, `Ã`, `â` and `Ð` only appear in this repo as the first byte of a mangled multi-byte character.
const MOJIBAKE: &[&str] = &["Â", "Ã", "â€", "âœ", "â†", "Ð"];

/// Extensions worth scanning: `.pine` scripts hold dense non-ASCII prose, and `.txt` covers `crates/guards/size-baseline.txt`, which `--tighten` rewrites by machine.
const SCANNED: &[&str] = &["rs", "pine", "txt"];

/// The UTF-8 byte-order mark; nothing in this repo carries one.
const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// Files whose non-ASCII content is the mechanism, not prose: this one (mangled sequences) and the language guard's fixtures.
const ALLOWED: &[&str] = &[
    "crates/guards/src/encoding.rs",
    "crates/guards/src/encoding_tests.rs",
    "crates/guards/src/language.rs",
    "crates/guards/src/language_tests.rs",
];

fn scan(dir: &Path, root: &Path, violations: &mut Vec<String>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        // Reported, not skipped: a quiet return would give a green verdict over sources nobody opened.
        Err(e) => {
            let relative = dir
                .strip_prefix(root)
                .unwrap_or(dir)
                .to_string_lossy()
                .replace('\\', "/");
            violations.push(format!("{relative}/: directory could not be listed: {e}"));
            return;
        }
    };
    for entry in entries {
        let path = entry.expect("dir entry is readable").path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            scan(&path, root, violations);
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if !in_scope(&relative) {
            continue;
        }
        inspect(&path, &relative, violations);
    }
}

/// Whether a workspace-relative path is one this guard reads; the single owner of that question, shared with [`check_file`] so the suite and the hook agree.
fn in_scope(relative: &str) -> bool {
    relative.starts_with("crates/")
        && !relative.split('/').any(|part| part == "target")
        && relative
            .rsplit_once('.')
            .is_some_and(|(_, ext)| SCANNED.contains(&ext))
}

/// The per-file half of the scan, shared with [`check_file`].
fn inspect(path: &Path, relative: &str, violations: &mut Vec<String>) {
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    if bytes.starts_with(BOM) {
        violations.push(format!("{relative}: starts with a UTF-8 BOM"));
    }
    let Ok(text) = String::from_utf8(bytes) else {
        violations.push(format!("{relative}: is not valid UTF-8"));
        return;
    };
    // Hoisted out of the loop; the exemption covers mojibake only, never the BOM or the welded-join check.
    let exempt_from_mojibake = ALLOWED.contains(&relative);
    for (line_no, line) in text.lines().enumerate() {
        if welded_doc_comments(line) {
            violations.push(format!(
                "{relative}:{}: two doc comments welded onto one line — an edit joined them \
                 without a newline",
                line_no + 1,
            ));
        }
        // The exemption is scoped to this loop: those two files are still checked for a BOM and a welded join.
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
}

/// Whether `line` carries a second `///` after the first one's text.
///
/// Only a second `///` that follows visible text on a doc line counts; `//// ` is a legal comment.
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
    let mut violations = Vec::new();
    scan(&root.join("crates"), root, &mut violations);
    // Every finding has one remedy, so the mapping is a wrap.
    violations
        .into_iter()
        .map(|v| Finding::new(v, REMEDY))
        .collect()
}

/// The same check for one file. A path outside `crates/`, or with an
/// extension the guard does not read, reports nothing.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !in_scope(relative) {
        return Vec::new();
    }
    let mut violations = Vec::new();
    inspect(&root.join(relative), relative, &mut violations);
    // Every finding has one remedy, so the mapping is a wrap.
    violations
        .into_iter()
        .map(|v| Finding::new(v, REMEDY))
        .collect()
}

#[cfg(test)]
#[path = "encoding_tests.rs"]
mod encoding_tests;
