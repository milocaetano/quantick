use super::*;
use crate::scratch_dir::ScratchDir;
use std::fs;

/// `count` production lines.
fn lines(count: usize) -> String {
    (0..count)
        .map(|index| format!("fn f{index}() {{}}\n"))
        .collect()
}

/// A scratch workspace whose `crates/ui-egui` holds `total` production lines
/// split over a source file and a build script, a test module that must
/// not count, and a baseline recording `ceiling`.
fn tree(total: usize, ceiling: usize) -> ScratchDir {
    let root = ScratchDir::new("app-lines");
    fs::create_dir_all(root.join("crates/ui-egui/src")).expect("app source is creatable");
    fs::create_dir_all(root.join("crates/ui-egui-core/src")).expect("sibling is creatable");
    fs::create_dir_all(root.join("crates/guards")).expect("guards dir is creatable");
    let half = total / 2;
    fs::write(
        root.join("crates/ui-egui/src/lib.rs"),
        format!(
            "{}#[cfg(test)]\nmod tests {{\n{}}}\n",
            lines(half),
            lines(50)
        ),
    )
    .expect("source is writable");
    fs::write(root.join("crates/ui-egui/build.rs"), lines(total - half))
        .expect("build script is writable");
    // A sibling whose name starts with `ui-egui` is not the UI crate.
    fs::write(root.join("crates/ui-egui-core/src/lib.rs"), lines(500))
        .expect("sibling is writable");
    crate::guard_manifest::write_section(
        root.path(),
        BASELINE_FILE,
        POLICY.section,
        &format!("!budget {ceiling}\n{ENTRY} {ceiling}\n"),
    )
    .expect("baseline is writable");
    root
}

#[test]
fn the_total_is_every_production_line_of_the_crate_and_nothing_beside_it() {
    let root = tree(300, 300);
    assert_eq!(measured(root.path()), Ok(300));
    assert!(check(root.path()).is_empty());
}

#[test]
fn growth_past_the_ceiling_fails() {
    let root = tree(301, 300);
    let findings = check(root.path());
    assert!(
        findings
            .iter()
            .any(|f| f.line.contains("301 production lines, ceiling 300 (+1)")),
        "{findings:?}"
    );
}

#[test]
fn a_shrink_past_the_slack_asks_for_the_ceiling_to_follow_it() {
    let root = tree(1000 - SLACK - 1, 1000);
    let findings = check(root.path());
    assert!(
        findings
            .iter()
            .any(|f| f.line.contains("tighten the entry")),
        "{findings:?}"
    );
    tighten(root.path()).expect("tighten runs");
    assert!(check(root.path()).is_empty(), "{:?}", check(root.path()));
}

#[test]
fn a_missing_entry_is_a_finding_not_a_free_pass() {
    let root = tree(10, 10);
    crate::guard_manifest::write_section(
        root.path(),
        BASELINE_FILE,
        POLICY.section,
        "!budget 10\n",
    )
    .expect("baseline is writable");
    assert!(!check(root.path()).is_empty());
}

#[test]
fn a_missing_crate_is_unmeasured_rather_than_zero() {
    let root = tree(10, 10);
    fs::remove_dir_all(root.join("crates/ui-egui")).expect("crate is removable");
    let findings = check(root.path());
    assert!(
        findings.iter().all(|f| f.remedy == UNMEASURED_REMEDY) && !findings.is_empty(),
        "{findings:?}"
    );
}

#[test]
fn only_the_crate_and_its_baseline_are_in_scope_at_edit_time() {
    let root = tree(301, 300);
    assert!(!check_file(root.path(), "crates/ui-egui/src/lib.rs").is_empty());
    assert!(!check_file(root.path(), BASELINE_FILE).is_empty());
    assert!(check_file(root.path(), "crates/ui-egui-core/src/lib.rs").is_empty());
    assert!(check_file(root.path(), "crates/ui-egui/tests/it.rs").is_empty());
}
