use super::*;

/// The whole rule, on a workspace of three files: an ordinary source that
/// asks for the temporary directory is a finding, the scratch module that
/// exists to ask is not, and neither is a file that never asks.
#[test]
fn only_a_scratch_module_may_ask_for_the_temporary_directory() {
    let root = crate::scratch_dir::ScratchDir::new("scratch-guard");
    fs::create_dir_all(root.join("crates/ui-egui/src")).expect("scratch dirs are creatable");
    fs::create_dir_all(root.join("crates/test-support/src")).expect("scratch dirs are creatable");
    fs::write(
        root.join("crates/test-support/src/scratch.rs"),
        format!("fn dir() {{ std::{NEEDLE}; }}\n"),
    )
    .expect("the scratch module is writable");
    fs::write(
        root.join("crates/ui-egui/src/leaky.rs"),
        format!("#[test]\nfn t() {{\n    let d = std::{NEEDLE}.join(\"x\");\n}}\n"),
    )
    .expect("the leaky test is writable");
    fs::write(
        root.join("crates/ui-egui/src/clean.rs"),
        "fn t() { let d = crate::scratch::ScratchDir::new(\"x\"); }\n",
    )
    .expect("the clean test is writable");

    let findings = check(root.path());
    assert_eq!(
        findings.len(),
        1,
        "one file asks and should not: {findings:#?}"
    );
    assert!(
        findings[0]
            .line
            .starts_with("crates/ui-egui/src/leaky.rs:3:"),
        "the finding names the file and the line: {}",
        findings[0].line
    );
}

/// The spelling does not save a leak. A qualified call, an imported bare
/// one, and a spaced-out path are the same call, and a needle that
/// insisted on `env::` saw only the first — so the regression this guard
/// exists to prevent could come back by changing an import.
#[test]
fn every_spelling_of_the_call_is_caught() {
    let root = crate::scratch_dir::ScratchDir::new("scratch-guard-spellings");
    fs::create_dir_all(root.join("crates/ui-egui/src")).expect("scratch dirs are creatable");
    // Built from `NEEDLE` rather than spelled out: a fixture that names
    // the call literally makes this file its own first finding.
    fs::write(
        root.join("crates/ui-egui/src/spellings.rs"),
        format!(
            "use std::env::temp_dir;
                 fn a() {{ let _ = std::env::{NEEDLE}); }}
                 fn b() {{ let _ = {NEEDLE}); }}
                 fn c() {{ let _ = std::env :: {NEEDLE}); }}
"
        ),
    )
    .expect("the source is writable");

    let lines: Vec<String> = check(root.path())
        .into_iter()
        .map(|finding| finding.line)
        .collect();
    assert_eq!(lines.len(), 3, "one per call, not per import: {lines:#?}");
    for (index, line) in lines.iter().enumerate() {
        assert!(
            line.starts_with(&format!("crates/ui-egui/src/spellings.rs:{}:", index + 2)),
            "the calls are on lines 2, 3 and 4: {line}"
        );
    }
}

/// A file the guard cannot read is a finding: silence there would let
/// an unreadable source pass as clean, the one outcome this guard family
/// exists to make impossible.
#[test]
fn a_source_that_cannot_be_read_is_reported() {
    let root = crate::scratch_dir::ScratchDir::new("scratch-guard-unreadable");
    fs::create_dir_all(root.join("crates/ui-egui/src")).expect("scratch dirs are creatable");
    let relative = "crates/ui-egui/src/undecodable.rs";
    // Not UTF-8, so `read_to_string` fails the way a locked or corrupt
    // file does, without needing platform-specific permissions.
    fs::write(root.join(relative), [0x66, 0x6e, 0xff, 0xfe, 0x0a])
        .expect("the fixture is writable");

    let from_scan = check(root.path());
    assert_eq!(from_scan.len(), 1, "the scan reports it: {from_scan:#?}");
    assert!(
        from_scan[0]
            .line
            .starts_with(&format!("{relative}: could not be read")),
        "{}",
        from_scan[0].line
    );
}

/// The guard's own source names the call it hunts for, and must not
/// report itself for doing so.
#[test]
fn the_guard_does_not_find_itself() {
    let findings = check(&crate::workspace_root());
    assert!(
        !findings
            .iter()
            .any(|finding| finding.line.starts_with("crates/guards/src/scratch.rs")),
        "the guard reported its own source: {findings:#?}"
    );
}
