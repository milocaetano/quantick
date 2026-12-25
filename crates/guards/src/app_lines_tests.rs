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
/// not count, and a manifest recording `cap`.
fn tree(total: usize, cap: usize) -> ScratchDir {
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
        crate::guard_manifest::MANIFEST_FILE,
        POLICY.section,
        &format!("{ENTRY} {cap}\n"),
    )
    .expect("manifest is writable");
    root
}

#[test]
fn the_total_is_every_production_line_of_the_crate_and_nothing_beside_it() {
    let root = tree(300, 300);
    assert_eq!(measured(root.path()), Ok(300));
    assert!(check(root.path()).is_empty());
}

#[test]
fn growth_past_the_cap_fails() {
    let root = tree(301, 300);
    let findings = check(root.path());
    assert!(
        findings
            .iter()
            .any(|f| f.line.contains("301 production lines, cap 300 (+1)")),
        "{findings:?}"
    );
}

#[test]
fn a_crate_far_under_the_cap_asks_for_nothing() {
    let root = tree(10, 5000);
    assert!(check(root.path()).is_empty(), "{:?}", check(root.path()));
}

#[test]
fn a_missing_entry_is_a_finding_not_a_free_pass() {
    let root = tree(10, 10);
    crate::guard_manifest::write_section(
        root.path(),
        crate::guard_manifest::MANIFEST_FILE,
        POLICY.section,
        "",
    )
    .expect("manifest is writable");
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
