use super::*;
use crate::scratch_dir::ScratchDir;
use std::fs;

/// `count` lines.
fn lines(count: usize) -> String {
    (0..count)
        .map(|index| format!("fn f{index}() {{}}\n"))
        .collect()
}

/// Write `text` at a workspace-relative path, creating its directory.
fn put(root: &ScratchDir, relative: &str, text: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("a file has a parent")).expect("dir is creatable");
    fs::write(path, text).expect("file is writable");
}

/// A workspace whose `crates/ui-egui` holds `big` lines in one test file and
/// 100 test lines spread over every other shape the split counts, with the
/// total recorded at `ceiling`.
fn tree(big: usize, ceiling: usize) -> ScratchDir {
    let root = ScratchDir::new("ui-tests");
    // Production 20, test 30: an inline module and a test-only declaration.
    put(
        &root,
        "crates/ui-egui/src/lib.rs",
        &format!(
            "{}#[cfg(test)]\n#[path = \"lib_tests.rs\"]\nmod lib_tests;\n#[cfg(test)]\nmod inline {{\n{}}}\n",
            lines(20),
            lines(24)
        ),
    );
    put(&root, "crates/ui-egui/src/lib_tests.rs", &lines(30));
    put(&root, "crates/ui-egui/src/pane/tests.rs", &lines(20));
    put(&root, "crates/ui-egui/tests/it.rs", &lines(20));
    put(
        &root,
        "crates/ui-egui/src/app/tests/big_tests.rs",
        &lines(big),
    );
    // Never counted: build output, and a sibling crate with a similar name.
    put(
        &root,
        "crates/ui-egui/target/debug/gen_tests.rs",
        &lines(5000),
    );
    put(&root, "crates/ui-egui-core/src/lib_tests.rs", &lines(5000));
    crate::guard_manifest::write_section(
        root.path(),
        LINES_BASELINE,
        LINES_POLICY.section,
        &format!("!budget {ceiling}\n{ENTRY} {ceiling}\n"),
    )
    .expect("lines baseline is writable");
    root
}

/// The counted test lines of [`tree`]: its big file, and the 100 small test
/// lines less the four structural ones in `lib.rs` (two `#[cfg(test)]`, a
/// `#[path]`, a `mod lib_tests;`).
fn total(big: usize) -> usize {
    96 + big
}

fn text(findings: &[Finding]) -> String {
    crate::lines(findings)
}

#[test]
fn the_test_line_set_is_what_size_treats_as_test_code() {
    let root = tree(1200, total(1200));
    assert_eq!(measured(root.path()), Ok(total(1200)));
    let production = app_lines::measured(root.path()).expect("production is measurable");
    assert_eq!(production, 20);
    // Per file: counting only ever removes lines from what size treats as
    // test code — a tracked file's non-production lines, an untracked file whole.
    for (path, counted) in measure_lines(root.path()).unwrap() {
        let source = fs::read_to_string(root.join(&path)).unwrap();
        let test_code = if size::tracked(&path) {
            source.lines().count() - size::production_lines(&source)
        } else {
            source.lines().count()
        };
        assert!(counted <= test_code, "{path}");
    }
    assert!(
        check(root.path()).is_empty(),
        "{}",
        text(&check(root.path()))
    );
}

// --- ui-test-lines ----------------------------------------------------------

#[test]
fn the_total_growing_fails_and_names_the_owner_crates() {
    let root = tree(500, total(500));
    put(&root, "crates/ui-egui/src/extra_tests.rs", &lines(3));
    let findings = check(root.path());
    assert!(
        text(&findings).contains("599 test lines, ceiling 596 (+3)"),
        "{}",
        text(&findings)
    );
    assert!(findings.iter().all(|f| f.remedy == LINES_REMEDY));
    assert!(LINES_REMEDY.contains("session, workspace, paper, shell-runtime"));
}

#[test]
fn a_new_file_that_moves_lines_keeps_the_total_and_one_that_adds_them_fails() {
    let root = tree(500, total(500));
    put(
        &root,
        "crates/ui-egui/src/app/tests/big_tests.rs",
        &lines(250),
    );
    put(
        &root,
        "crates/ui-egui/src/app/tests/moved_tests.rs",
        &lines(250),
    );
    assert!(
        check(root.path()).is_empty(),
        "{}",
        text(&check(root.path()))
    );
    put(
        &root,
        "crates/ui-egui/src/app/tests/new_tests.rs",
        &lines(1),
    );
    assert!(text(&check(root.path())).contains("(+1)"));
}

#[test]
fn a_shrunk_total_is_tightened_by_a_cut_fragment() {
    let root = tree(500, total(500) + SLACK + 1);
    let findings = check(root.path());
    assert!(
        findings.iter().all(|f| f.cleanup) && text(&findings).contains("tighten the entry"),
        "{}",
        text(&findings)
    );
    let applied = tighten_lines(root.path()).expect("tighten runs");
    assert!(!applied.is_empty());
    assert!(root.join(LINES_POLICY.raises_dir()).is_dir());
    assert!(
        check(root.path()).is_empty(),
        "{}",
        text(&check(root.path()))
    );
    assert_eq!(
        LINES_POLICY
            .baseline(root.path())
            .unwrap()
            .entry(ENTRY)
            .unwrap()
            .ceiling,
        total(500)
    );
    // Within the slack there is nothing to cut, and nothing is written.
    assert!(tighten_lines(root.path()).unwrap().is_empty());
}

#[test]
fn tighten_never_raises_the_total() {
    let root = tree(500, total(500) - 1);
    assert!(tighten_lines(root.path()).unwrap().is_empty());
    assert!(!check(root.path()).is_empty());
}

#[test]
fn a_missing_entry_or_crate_is_a_finding_not_a_free_pass() {
    let root = tree(500, total(500));
    crate::guard_manifest::write_section(
        root.path(),
        LINES_BASELINE,
        LINES_POLICY.section,
        "!budget 596\n",
    )
    .expect("lines baseline is writable");
    let findings = check(root.path());
    assert!(
        findings.iter().any(|f| f.remedy == BASELINE_REMEDY),
        "{}",
        text(&findings)
    );
    fs::remove_dir_all(root.join("crates/ui-egui")).unwrap();
    let findings = check(root.path());
    assert!(
        !findings.is_empty() && findings.iter().all(|f| f.remedy == UNMEASURED_REMEDY),
        "{}",
        text(&findings)
    );
    assert!(tighten_lines(root.path()).is_err());
}

#[test]
fn structural_lines_are_not_counted_and_comments_are() {
    let source = "\
use super::*;
pub(crate) use std::{
    fs,
    path::Path,
};

#[cfg(test)]
#[path = \"x_tests.rs\"]
mod x_tests;
pub mod y; // a trailing comment
// A comment counts.
#[test]
fn works() {}
";
    assert_eq!(test_lines("crates/ui-egui/src/a_tests.rs", source), 3);
}

#[test]
fn a_use_line_with_trailing_code_ends_its_run() {
    for source in [
        "use a::b; /* c */\nfn counted() {}\n",
        "use a::b; }\nfn counted() {}\n",
    ] {
        assert_eq!(
            test_lines("crates/ui-egui/src/a_tests.rs", source),
            1,
            "{source}"
        );
    }
}

#[test]
fn a_moves_only_split_keeps_the_total_without_a_fragment() {
    let root = tree(500, total(500));
    let tests: String = (0..300)
        .map(|index| format!("#[test]\nfn t{index}() {{}}\n"))
        .collect();
    put(
        &root,
        "crates/ui-egui/src/app/tests/whole_tests.rs",
        &format!("use super::*;\nuse crate::x::{{a, b}};\n\n{tests}"),
    );
    // The new file is test code the baseline never saw; record it first.
    let before = measured(root.path()).unwrap();
    crate::guard_manifest::write_section(
        root.path(),
        LINES_BASELINE,
        LINES_POLICY.section,
        &format!("!budget {before}\n{ENTRY} {before}\n"),
    )
    .expect("lines baseline is writable");
    assert!(
        check(root.path()).is_empty(),
        "{}",
        text(&check(root.path()))
    );
    fs::remove_file(root.join("crates/ui-egui/src/app/tests/whole_tests.rs")).unwrap();
    let mut parent = String::from("use super::*;\n\n");
    for (piece, range) in [("open", 0..100), ("close", 100..200), ("drag", 200..300)] {
        parent.push_str(&format!(
            "#[path = \"whole/{piece}_tests.rs\"]\nmod {piece}_tests;\n"
        ));
        let body: String = range
            .map(|index| format!("#[test]\nfn t{index}() {{}}\n"))
            .collect();
        put(
            &root,
            &format!("crates/ui-egui/src/app/tests/whole/{piece}_tests.rs"),
            &format!("use super::*;\nuse crate::x::{{\n    a,\n    b,\n}};\n\n{body}"),
        );
    }
    put(&root, "crates/ui-egui/src/app/tests/whole/mod.rs", &parent);
    assert!(measured(root.path()).unwrap() <= before);
    assert!(
        check(root.path()).is_empty(),
        "{}",
        text(&check(root.path()))
    );
    assert!(!root.join(LINES_POLICY.raises_dir()).exists());
}

#[test]
fn no_failure_message_asks_for_a_raise() {
    for remedy in [LINES_REMEDY, BUDGET_SLACK_REMEDY, BASELINE_REMEDY] {
        assert!(!remedy.contains("raise"), "{remedy}");
    }
}

#[test]
fn the_crate_and_its_baseline_are_in_scope_at_edit_time() {
    let root = tree(1201, total(1200));
    assert!(!check_file(root.path(), "crates/ui-egui/src/app/tests/big_tests.rs").is_empty());
    assert!(!check_file(root.path(), "crates/ui-egui/tests/it.rs").is_empty());
    assert!(!check_file(root.path(), LINES_BASELINE).is_empty());
    assert!(check_file(root.path(), "crates/ui-egui-core/src/lib_tests.rs").is_empty());
    assert!(check_file(root.path(), "crates/ui-egui/target/debug/gen_tests.rs").is_empty());
}

// --- against the merge base -------------------------------------------------

fn guard() -> &'static crate::Guard {
    crate::GUARDS
        .iter()
        .find(|guard| guard.name == "ui-tests")
        .expect("the guard is registered")
}

#[test]
fn growth_against_the_merge_base_needs_a_signed_fragment() {
    let base = tree(500, total(500));
    let head = tree(500, total(500));
    put(&head, "crates/ui-egui/src/new_tests.rs", &lines(5));
    // A fragment is the only way the number moves, and it is a file a
    // reviewer sees; the baseline itself stays as the base recorded it.
    put(
        &head,
        &format!("{}/ui-test-lines--b.txt", LINES_POLICY.raises_dir()),
        &format!("{ENTRY} +5\n!budget +5\n"),
    );
    assert!(
        check(head.path()).is_empty(),
        "{}",
        text(&check(head.path()))
    );
    let findings = crate::delta::check(head.path(), base.path(), guard());
    assert!(findings.is_empty(), "{}", text(&findings));
    // Unsigned, the same growth fails.
    fs::remove_dir_all(head.join(LINES_POLICY.raises_dir())).unwrap();
    assert!(!crate::delta::check(head.path(), base.path(), guard()).is_empty());
}
