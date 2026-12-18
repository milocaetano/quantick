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
    fs::write(
        root.join(ALLOWLIST_FILE),
        format!("[{ALLOWLIST_SECTION}]\n{allowlist}"),
    )
    .expect("the allowlist is writable");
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
            ":2: `crates/stores/src/m.rs fs::write` signs no reason",
        ),
        (
            "crates/stores/src/m.rs fs::read a reason\n",
            ":2: `fs::read` is not a call this guard scans for",
        ),
        (
            "crates/stores/src/m.rs fs::write a\ncrates/stores/src/m.rs fs::write b\n",
            ":3: crates/stores/src/m.rs fs::write is already signed on line 2",
        ),
        (
            "crates/stores/src/m.rs fs::write a\ncrates/stores/src/m.rs fs::rename b\n",
            ":3: signs `fs::rename` in crates/stores/src/m.rs, which no longer calls it",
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

/// Every shell-layer crate is scanned: the window and its runtime both hold
/// the trader's paths, so a write that moves between them stays in view.
#[test]
fn every_shell_layer_crate_is_scanned() {
    for name in crate::graph::SHELL_LAYER {
        assert!(
            SCANNED_CRATES.contains(name),
            "`{name}` is in the shell layer and the durable-write scan skips it"
        );
    }
}

/// A raw write in the shell's runtime is a finding like one in the window.
#[test]
fn a_raw_write_in_the_shell_runtime_is_a_finding() {
    assert!(in_scope("crates/shell-runtime/src/paper_home.rs"));
    assert!(!in_scope("crates/shell-runtime/src/paper_home_tests.rs"));
    assert_eq!(
        hits("fn save() { std::fs::write(\"a\", b\"\"); }\n")
            .into_iter()
            .map(|(line, raw)| (line, raw.name))
            .collect::<Vec<_>>(),
        [(1, "fs::write")]
    );
}
