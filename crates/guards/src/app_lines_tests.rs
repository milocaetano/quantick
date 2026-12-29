use super::*;
use crate::scratch_dir::ScratchDir;

/// The counted test lines of [`tree`]: 100 small ones less the four structural
/// ones in `lib.rs` (two `#[cfg(test)]`, a `#[path]`, a `mod lib_tests;`).
const SMALL_TESTS: usize = 96;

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

/// Record `body` as the whole `[app-lines]` section.
fn record(root: &ScratchDir, body: &str) {
    crate::guard_manifest::write_section(
        root.path(),
        crate::guard_manifest::MANIFEST_FILE,
        POLICY.section,
        body,
    )
    .expect("manifest is writable");
}

/// A workspace whose `crates/ui-egui` holds `production` lines over a source
/// file and a build script, `big` lines in one test file and [`SMALL_TESTS`]
/// over every other shape the split counts, with the caps recorded.
fn tree(production: usize, big: usize, caps: (usize, usize)) -> ScratchDir {
    let root = ScratchDir::new("app-lines");
    put(
        &root,
        "crates/ui-egui/src/lib.rs",
        &format!(
            "{}#[cfg(test)]\n#[path = \"lib_tests.rs\"]\nmod lib_tests;\n#[cfg(test)]\nmod inline {{\n{}}}\n",
            lines(production - 5),
            lines(24)
        ),
    );
    put(&root, "crates/ui-egui/build.rs", &lines(5));
    put(&root, "crates/ui-egui/src/lib_tests.rs", &lines(30));
    put(&root, "crates/ui-egui/src/pane/tests.rs", &lines(20));
    put(&root, "crates/ui-egui/tests/it.rs", &lines(20));
    put(&root, "crates/ui-egui/src/app/tests/big.rs", &lines(big));
    // Never counted: build output, and a sibling crate with a similar name.
    put(&root, "crates/ui-egui/target/debug/gen.rs", &lines(5000));
    put(&root, "crates/ui-egui-core/src/lib.rs", &lines(5000));
    put(&root, "crates/ui-egui-core/src/lib_tests.rs", &lines(5000));
    record(
        &root,
        &format!("{PRODUCTION} {}\n{TESTS} {}\n", caps.0, caps.1),
    );
    root
}

fn totals(root: &ScratchDir) -> (usize, usize) {
    let [production, tests] = measured(root.path()).expect("the tree is measurable");
    assert_eq!((&*production.0, &*tests.0), (PRODUCTION, TESTS));
    (production.1, tests.1)
}

#[test]
fn each_half_is_counted_whole_and_nothing_beside_the_crate() {
    let root = tree(300, 1200, (300, SMALL_TESTS + 1200));
    assert_eq!(totals(&root), (300, SMALL_TESTS + 1200));
    assert_eq!(crate::lines(&check(root.path())), "");
}

#[test]
fn growth_of_either_half_past_its_cap_fails() {
    for (production, big, expected) in [
        (
            301,
            500,
            "  crates/ui-egui production: 301 lines, cap 300 (+1)",
        ),
        (300, 503, "  crates/ui-egui tests: 599 lines, cap 596 (+3)"),
    ] {
        let root = tree(production, big, (300, SMALL_TESTS + 500));
        assert_eq!(check(root.path()), [Finding::new(expected, REMEDY)]);
    }
}

#[test]
fn totals_far_under_their_caps_ask_for_nothing() {
    let root = tree(10, 10, (5000, 5000));
    assert_eq!(crate::lines(&check(root.path())), "");
}

#[test]
fn a_missing_cap_is_a_finding_not_a_free_pass() {
    let production = "  crates/ui-egui production: 10 lines, and no cap in [app-lines]";
    let tests = "  crates/ui-egui tests: 106 lines, and no cap in [app-lines]";
    for (body, missing) in [
        ("", vec![production, tests]),
        ("crates/ui-egui production 5000\n", vec![tests]),
        ("crates/ui-egui tests 5000\n", vec![production]),
    ] {
        let root = tree(10, 10, (5000, 5000));
        record(&root, body);
        let findings = check(root.path());
        assert_eq!(crate::lines(&findings), missing.join("\n"), "{body:?}");
        assert!(findings.iter().all(|f| f.remedy == SECTION_REMEDY));
    }
}

#[test]
fn a_missing_crate_is_unmeasured_rather_than_zero() {
    let root = tree(10, 10, (5000, 5000));
    fs::remove_dir_all(root.join("crates/ui-egui")).expect("crate is removable");
    let findings = check(root.path());
    assert!(
        !findings.is_empty() && findings.iter().all(|f| f.remedy == UNMEASURED_REMEDY),
        "{findings:?}"
    );
}

#[test]
fn structural_test_lines_are_not_counted_and_comments_are() {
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
    for (source, tests) in [
        (source, 3),
        // A `use` line with trailing code ends its run.
        ("use a::b; /* c */\nfn counted() {}\n", 1),
        ("use a::b; }\nfn counted() {}\n", 1),
    ] {
        let path = "crates/ui-egui/src/a_tests.rs";
        assert_eq!(split(path, source), (0, tests), "{source}");
    }
}

#[test]
fn a_moves_only_split_of_a_test_file_keeps_the_total() {
    let body = |range: std::ops::Range<usize>| -> String {
        range
            .map(|index| format!("#[test]\nfn t{index}() {{}}\n"))
            .collect()
    };
    let root = tree(10, 500, (10, 0));
    let whole = "crates/ui-egui/src/app/tests/whole_tests.rs";
    let header = "use super::*;\nuse crate::x::{a, b};\n\n";
    put(&root, whole, &format!("{header}{}", body(0..300)));
    let before = totals(&root);
    fs::remove_file(root.join(whole)).expect("file is removable");
    let mut parent = String::from("use super::*;\n\n");
    for (piece, range) in [("open", 0..100), ("close", 100..200), ("drag", 200..300)] {
        parent.push_str(&format!(
            "#[path = \"whole/{piece}_tests.rs\"]\nmod {piece}_tests;\n"
        ));
        put(
            &root,
            &format!("crates/ui-egui/src/app/tests/whole/{piece}_tests.rs"),
            &format!(
                "use super::*;\nuse crate::x::{{\n    a,\n    b,\n}};\n\n{}",
                body(range)
            ),
        );
    }
    put(&root, "crates/ui-egui/src/app/tests/whole/mod.rs", &parent);
    assert_eq!(totals(&root), before);
}
