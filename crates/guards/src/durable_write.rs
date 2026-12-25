//! The trader's files are written through one durable helper, or signed for.
//!
//! `crates/workspace/src/durable_file.rs` owns the only safe way to replace a
//! user-state file: the session write gate, a temp sibling synced to the disk,
//! then a rename over the file. `crates/stores/src/atomic_write.rs` puts the
//! store's own refusal in front of it. A raw `std::fs::write` truncates before
//! it writes, so a crash mid-write leaves half a file; a hand-rolled
//! temp-then-rename that skips the sync can leave an empty one after a power
//! loss; and both skip the gate that keeps a saves-off session from touching
//! the trader's files. None of that fails a test: the suite never crashes
//! mid-write.
//!
//! So production source in the crates that write the trader's state —
//! [`SCANNED_CRATES`] — may not name a raw write call ([`RAW_WRITES`]) unless
//! [`ALLOWLIST_FILE`] signs for that call in that file with a reason. The
//! deliberate exceptions are writes that are not a document replaced in place:
//! an append-only journal, a marker that signals by existing, an exclusive
//! `create_new` staging file, an export the trader asked for, and the helper
//! itself.
//!
//! The scan is [`crate::headless`]'s: production source only, comments
//! stripped, needles matched as whole identifier sequences, and a stale or
//! unsigned allowlist entry is itself a finding.

use std::fs;
use std::path::Path;

use crate::{Finding, headless, lex};

/// The crates whose production source writes the trader's state: the store
/// owners, `strategy`, whose presets the trader keeps, and every
/// crate of the shell layer ([`crate::graph::SHELL_LAYER`]),
/// so a raw write that moves out of `ui-egui` into the shell's runtime does
/// not leave the scan. A test holds the two lists together.
pub const SCANNED_CRATES: &[&str] = &[
    "stores",
    "paper",
    "strategy",
    "workspace",
    "drawings",
    "ui-egui",
    "shell-runtime",
];

/// One raw write call: how a finding names it, the identifier sequence that
/// finds it, and what it gets wrong.
pub struct RawWrite {
    /// The spelling a finding uses and an allowlist line names.
    pub name: &'static str,
    /// The consecutive identifiers that constitute a hit.
    pub identifiers: &'static [&'static str],
    /// Why it is not the durable path, for the finding's prose.
    pub because: &'static str,
}

/// Every call the scan looks for.
///
/// `OpenOptions` and `File::options` are matched whole rather than only with
/// a `.write(true)` after them: the builder spans lines and statements, and
/// every use in these crates opens a file to write it.
pub const RAW_WRITES: &[RawWrite] = &[
    RawWrite {
        name: "fs::write",
        identifiers: &["fs", "write"],
        because: "truncates the file before writing it",
    },
    RawWrite {
        name: "File::create",
        identifiers: &["File", "create"],
        because: "truncates the file before writing it",
    },
    RawWrite {
        name: "File::create_new",
        identifiers: &["File", "create_new"],
        because: "writes a file by hand",
    },
    RawWrite {
        name: "OpenOptions",
        identifiers: &["OpenOptions"],
        because: "opens a file for writing by hand",
    },
    RawWrite {
        name: "File::options",
        identifiers: &["File", "options"],
        because: "opens a file for writing by hand",
    },
    RawWrite {
        name: "fs::rename",
        identifiers: &["fs", "rename"],
        because: "renames by hand, skipping the sync and the write gate",
    },
    RawWrite {
        name: "fs::hard_link",
        identifiers: &["fs", "hard_link"],
        because: "installs a file by hand, skipping the write gate",
    },
    RawWrite {
        name: "fs::copy",
        identifiers: &["fs", "copy"],
        because: "writes the destination in place",
    },
];

/// Where the signed exceptions live.
pub const ALLOWLIST_FILE: &str = crate::guard_manifest::MANIFEST_FILE;
pub const ALLOWLIST_SECTION: &str = "durable-write";

/// What the guard asks for when production source writes a file by hand.
pub const REMEDY: &str = "Replace the trader's files through the one durable helper: in \
     `stores`, `crate::atomic_write::atomic_write(path, bytes)` (the store gate, then \
     `durable_file::replace`); elsewhere `quantick_workspace::durable_file::replace(path, \
     bytes)` — a synced temp sibling renamed over the file, after the session write gate — or \
     `durable_file::write_synced` for a staged file a later rename installs. A write that is \
     not a document replaced in place (an append-only journal, a marker that signals by \
     existing, an export the trader asked for) signs in \
     the [durable-write] section of `crates/guards/manifest.txt` with the file, the call and the reason.";

/// What the guard asks for when an allowlist line is malformed or stale.
pub const REMEDY_STALE: &str = "Every line in the [durable-write] section of `crates/guards/manifest.txt` is \
     blank, a `#` comment, or `<path> <call> <reason>`, with `<call>` spelled as this guard \
     names it. An entry the source no longer needs permits nothing: delete the line.";

/// One signed exception.
struct Allowed {
    path: String,
    call: String,
    line: usize,
}

/// Read the allowlist; a malformed line is a finding and no exception. A
/// missing file is an empty list, so deleting it never passes the check.
fn allowlist(root: &Path) -> (Vec<Allowed>, Vec<Finding>) {
    let mut allowed: Vec<Allowed> = Vec::new();
    let mut findings = Vec::new();
    let Ok(lines) = crate::guard_manifest::read_section(root, ALLOWLIST_FILE, ALLOWLIST_SECTION)
    else {
        return (allowed, findings);
    };
    for section_line in &lines {
        let line = section_line.line + 1;
        let content = section_line.raw.trim();
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        let mut fields = content.splitn(3, char::is_whitespace);
        let (path, call, reason) = (
            fields.next().unwrap_or_default(),
            fields.next().unwrap_or_default(),
            fields.next().unwrap_or_default(),
        );
        let problem = if reason.trim().is_empty() {
            Some(format!("`{content}` signs no reason"))
        } else if !RAW_WRITES.iter().any(|raw| raw.name == call) {
            Some(format!("`{call}` is not a call this guard scans for"))
        } else {
            allowed
                .iter()
                .find(|known| known.path == path && known.call == call)
                .map(|first| format!("{path} {call} is already signed on line {}", first.line))
        };
        match problem {
            Some(problem) => findings.push(Finding::new(
                format!("{ALLOWLIST_FILE}:{line}: {problem}"),
                REMEDY_STALE,
            )),
            None => allowed.push(Allowed {
                path: path.to_owned(),
                call: call.to_owned(),
                line,
            }),
        }
    }
    (allowed, findings)
}

/// Whether a workspace-relative path is production source this guard reads.
fn in_scope(relative: &str) -> bool {
    relative.ends_with(".rs")
        && !lex::is_test_file(relative)
        && SCANNED_CRATES
            .iter()
            .any(|name| relative.starts_with(&format!("crates/{name}/src/")))
}

/// Every raw write in one file's production source: line number and call.
fn hits(source: &str) -> Vec<(usize, &'static RawWrite)> {
    let mut found = Vec::new();
    for (number, line) in headless::numbered_production_lines(source) {
        let tokens = headless::code_identifiers(line);
        for raw in RAW_WRITES {
            if headless::contains_sequence(&tokens, raw.identifiers) {
                found.push((number, raw));
            }
        }
    }
    found
}

fn finding(path: &str, line: usize, raw: &RawWrite) -> Finding {
    Finding::new(
        format!(
            "{path}:{line}: `{}` {} — use `atomic_write` (stores) or \
             `durable_file::replace`, or sign it in {ALLOWLIST_FILE}",
            raw.name, raw.because
        ),
        REMEDY,
    )
}

/// Every unsigned raw write in the scanned crates, plus every malformed or
/// stale allowlist entry.
pub fn check(root: &Path) -> Vec<Finding> {
    let (allowed, mut findings) = allowlist(root);
    let mut used = vec![false; allowed.len()];
    let listing = headless::rust_sources(root, SCANNED_CRATES, &in_scope);
    for missed in &listing.missed {
        findings.push(Finding::new(missed.to_string(), REMEDY));
    }
    for path in &listing.files {
        let Ok(source) = fs::read_to_string(root.join(path)) else {
            findings.push(Finding::new(format!("{path}: could not be read"), REMEDY));
            continue;
        };
        for (line, raw) in hits(&source) {
            match allowed
                .iter()
                .position(|a| &a.path == path && a.call == raw.name)
            {
                Some(index) => used[index] = true,
                None => findings.push(finding(path, line, raw)),
            }
        }
    }
    for (entry, was_used) in allowed.iter().zip(used) {
        if !was_used {
            findings.push(Finding::new(
                format!(
                    "{ALLOWLIST_FILE}:{}: signs `{}` in {}, which no longer calls it — delete \
                     the line",
                    entry.line, entry.call, entry.path
                ),
                REMEDY_STALE,
            ));
        }
    }
    findings
}

/// The same scan for one file, for the edit-time hook. Allowlist problems are
/// the whole-repo run's to report, as in [`headless::check_file`]: editing one
/// file says nothing about another file's exception.
pub fn check_file(root: &Path, relative: &str) -> Vec<Finding> {
    if !in_scope(relative) {
        return Vec::new();
    }
    let (allowed, mut findings) = allowlist(root);
    findings.retain(|f| f.remedy != REMEDY_STALE);
    let Ok(source) = fs::read_to_string(root.join(relative)) else {
        findings.push(Finding::new(
            format!("{relative}: could not be read"),
            REMEDY,
        ));
        return findings;
    };
    for (line, raw) in hits(&source) {
        if !allowed
            .iter()
            .any(|a| a.path == relative && a.call == raw.name)
        {
            findings.push(finding(relative, line, raw));
        }
    }
    findings
}

#[cfg(test)]
#[path = "durable_write_tests.rs"]
mod durable_write_tests;
