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

use crate::{Finding, headless};

/// The crates whose production source writes the trader's state.
pub const SCANNED_CRATES: &[&str] = &["stores", "paper", "workspace", "ui-egui"];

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
pub const ALLOWLIST_FILE: &str = "crates/guards/durable-write-allowlist.txt";

/// What the guard asks for when production source writes a file by hand.
pub const REMEDY: &str = "Replace the trader's files through the one durable helper: in \
     `stores`, `crate::atomic_write::atomic_write(path, bytes)` (the store gate, then \
     `durable_file::replace`); elsewhere `quantick_workspace::durable_file::replace(path, \
     bytes)` — a synced temp sibling renamed over the file, after the session write gate — or \
     `durable_file::write_synced` for a staged file a later rename installs. A write that is \
     not a document replaced in place (an append-only journal, a marker that signals by \
     existing, an export the trader asked for) signs in \
     `crates/guards/durable-write-allowlist.txt` with the file, the call and the reason.";

/// What the guard asks for when an allowlist line is malformed or stale.
pub const REMEDY_STALE: &str = "Every line in `crates/guards/durable-write-allowlist.txt` is \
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
    let Ok(text) = fs::read_to_string(root.join(ALLOWLIST_FILE)) else {
        return (allowed, findings);
    };
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let content = raw.trim();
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
        && !headless::is_test_path(relative)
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
    let (paths, unlisted) = headless::rust_sources(root, SCANNED_CRATES, &in_scope);
    for problem in unlisted {
        findings.push(Finding::new(problem, REMEDY));
    }
    for path in &paths {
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
mod tests {
    use super::*;
    use crate::scratch_dir::ScratchDir;

    /// A scratch workspace: one source file and the allowlist.
    fn workspace(file: &str, source: &str, allowlist: &str) -> ScratchDir {
        let root = ScratchDir::new("durable-write");
        let path = root.join(file);
        fs::create_dir_all(path.parent().expect("the file has a directory"))
            .expect("scratch dirs are creatable");
        fs::write(&path, source).expect("the source is writable");
        fs::create_dir_all(root.join("crates/guards")).expect("guards dir is creatable");
        fs::write(root.join(ALLOWLIST_FILE), allowlist).expect("the allowlist is writable");
        root
    }

    fn lines(findings: &[Finding]) -> Vec<&str> {
        findings.iter().map(|f| f.line.as_str()).collect()
    }

    #[test]
    fn a_raw_write_in_a_store_names_the_file_the_line_and_the_helper() {
        let root = workspace(
            "crates/stores/src/thing.rs",
            "fn save(p: &Path) {\n    std::fs::write(p, \"x\").unwrap();\n}\n",
            "",
        );
        let findings = check(root.path());
        assert_eq!(
            lines(&findings),
            vec![format!(
                "crates/stores/src/thing.rs:2: `fs::write` truncates the file before writing \
                 it — use `atomic_write` (stores) or `durable_file::replace`, or sign it in \
                 {ALLOWLIST_FILE}"
            )]
        );
        assert_eq!(findings[0].remedy, REMEDY);
    }

    /// One line per call, so a needle that stops matching is a named failure.
    #[test]
    fn every_raw_write_is_found() {
        let source = "\
fn a(p: &Path) { std::fs::write(p, b\"\").ok(); }
fn b(p: &Path) { let _ = File::create(p); }
fn c(p: &Path) { let _ = std::fs::File::create_new(p); }
fn d(p: &Path) { let _ = std::fs::OpenOptions::new().append(true).open(p); }
fn e(p: &Path) { let _ = File::options().write(true).open(p); }
fn f(a: &Path, b: &Path) { std::fs::rename(a, b).ok(); }
fn g(a: &Path, b: &Path) { std::fs::hard_link(a, b).ok(); }
fn h(a: &Path, b: &Path) { std::fs::copy(a, b).ok(); }
";
        let root = workspace("crates/paper/src/lib.rs", source, "");
        let found = check(root.path());
        assert_eq!(found.len(), RAW_WRITES.len(), "{:#?}", lines(&found));
        for (row, raw) in RAW_WRITES.iter().enumerate() {
            assert!(
                found[row].line.starts_with(&format!(
                    "crates/paper/src/lib.rs:{}: `{}`",
                    row + 1,
                    raw.name
                )),
                "row {}: `{}` was not found on its line: {:#?}",
                row + 1,
                raw.name,
                lines(&found)
            );
        }
    }

    /// Reads, comments, test code and unscanned crates are not hits.
    #[test]
    fn what_is_not_a_raw_write() {
        let cases = [
            (
                "crates/stores/src/a.rs",
                "fn r(p: &Path) { std::fs::read_to_string(p).ok(); }\n",
            ),
            (
                "crates/stores/src/b.rs",
                "//! never std::fs::write here\nfn x() {} // nor fs::rename\n",
            ),
            (
                "crates/stores/src/c.rs",
                "fn x() {}\n#[cfg(test)]\nmod tests {\n    fn t() { std::fs::write(\"a\", \"b\").unwrap(); }\n}\n",
            ),
            (
                "crates/stores/src/d_tests.rs",
                "fn t() { std::fs::write(\"a\", \"b\").unwrap(); }\n",
            ),
            (
                "crates/feed/src/rates.rs",
                "fn w() { std::fs::write(\"a\", \"b\").unwrap(); }\n",
            ),
            (
                "crates/workspace/src/book.rs",
                "fn n(b: &mut Book) { b.rename(1, \"x\"); }\n",
            ),
        ];
        for (file, source) in cases {
            let root = workspace(file, source, "");
            assert!(
                check(root.path()).is_empty(),
                "{file}: {:#?}",
                lines(&check(root.path()))
            );
        }
    }

    #[test]
    fn a_signed_entry_silences_exactly_its_own_call_in_its_own_file() {
        let source = "fn j(p: &Path) { std::fs::OpenOptions::new().append(true).open(p).ok(); }\n\
                      fn m(p: &Path) { std::fs::write(p, \"\").ok(); }\n";
        let root = workspace(
            "crates/paper/src/journal.rs",
            source,
            "crates/paper/src/journal.rs OpenOptions an append-only journal\n",
        );
        assert_eq!(
            lines(&check(root.path())),
            vec![format!(
                "crates/paper/src/journal.rs:2: `fs::write` truncates the file before writing \
                 it — use `atomic_write` (stores) or `durable_file::replace`, or sign it in \
                 {ALLOWLIST_FILE}"
            )]
        );
    }

    #[test]
    fn a_malformed_or_stale_entry_is_a_finding() {
        let source = "fn m(p: &Path) { std::fs::write(p, \"\").ok(); }\n";
        let cases = [
            (
                "crates/stores/src/m.rs fs::write\n",
                ":1: `crates/stores/src/m.rs fs::write` signs no reason",
            ),
            (
                "crates/stores/src/m.rs fs::read a reason\n",
                ":1: `fs::read` is not a call this guard scans for",
            ),
            (
                "crates/stores/src/m.rs fs::write a\ncrates/stores/src/m.rs fs::write b\n",
                ":2: crates/stores/src/m.rs fs::write is already signed on line 1",
            ),
            (
                "crates/stores/src/m.rs fs::write a\ncrates/stores/src/m.rs fs::rename b\n",
                ":2: signs `fs::rename` in crates/stores/src/m.rs, which no longer calls it",
            ),
        ];
        for (allowlist, expected) in cases {
            let root = workspace("crates/stores/src/m.rs", source, allowlist);
            let found = check(root.path());
            assert!(
                found
                    .iter()
                    .any(|f| f.line.contains(expected) && f.remedy == REMEDY_STALE),
                "{allowlist:?}: {:#?}",
                lines(&found)
            );
        }
    }

    #[test]
    fn the_hook_reads_scanned_production_source_and_skips_allowlist_problems() {
        let root = workspace(
            "crates/ui-egui/src/export.rs",
            "fn e(p: &Path) { std::fs::write(p, \"\").ok(); }\n",
            "crates/ui-egui/src/gone.rs fs::write a removed export\n\
             crates/ui-egui/src/gone.rs fs::write signed twice\n\
             crates/ui-egui/src/other.rs fs::copy\n",
        );
        let found = check_file(root.path(), "crates/ui-egui/src/export.rs");
        assert_eq!(found.len(), 1, "{:#?}", lines(&found));
        assert!(
            found[0]
                .line
                .starts_with("crates/ui-egui/src/export.rs:1: `fs::write`")
        );
        assert!(check_file(root.path(), "crates/ui-egui/src/export_tests.rs").is_empty());
        assert!(check_file(root.path(), "crates/feed/src/rates.rs").is_empty());
    }
}
