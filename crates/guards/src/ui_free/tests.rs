use super::*;
use crate::lines;
use crate::scratch_dir::ScratchDir;
use std::fs;

/// A file that names the UI library in code, and so costs nothing here.
const UI_FILE: &str =
    "use eframe::egui;\n\npub fn draw(ui: &mut egui::Ui) {\n    ui.label(\"x\");\n}\n";

/// `count` production lines that never name the UI library.
fn ui_free(count: usize) -> String {
    (0..count)
        .map(|index| format!("fn f{index}() {{}}\n"))
        .collect()
}

/// A scratch workspace holding `crates/ui-egui/src` with `files`, the baseline
/// recording `ceiling` for both the entry and the budget, opened by the
/// `!exempt` lines `exemptions`.
fn tree(files: &[(&str, String)], ceiling: usize, exemptions: &str) -> ScratchDir {
    let root = ScratchDir::new("ui-free");
    fs::create_dir_all(root.join("crates/ui-egui/src")).expect("app source is creatable");
    fs::create_dir_all(root.join("crates/guards")).expect("guards dir is creatable");
    for (path, source) in files {
        write(&root, path, source);
    }
    let text = exemptions.to_owned() + &baseline(ceiling, ceiling);
    fs::write(root.join(BASELINE_FILE), text).expect("baseline is writable");
    root
}

fn write(root: &ScratchDir, path: &str, source: &str) {
    let path = root.join("crates/ui-egui/src").join(path);
    fs::create_dir_all(path.parent().expect("a source has a parent")).expect("dir is creatable");
    fs::write(path, source).expect("source is writable");
}

fn baseline(entry: usize, budget: usize) -> String {
    format!("# fixture\n!budget {budget}\n{ENTRY} {entry}\n")
}

fn write_baseline(root: &ScratchDir, entry: usize, budget: usize) {
    fs::write(root.join(BASELINE_FILE), baseline(entry, budget)).expect("baseline is writable");
}

#[test]
fn code_naming_either_ui_identifier_makes_a_file_ui_code() {
    assert!(names_ui(&["use eframe::egui::Ui;"]));
    assert!(names_ui(&["    let red = egui::Color32::RED;"]));
    assert!(names_ui(&["fn run() -> eframe::Result<()> {"]));
    assert!(!names_ui(&["fn ship() {}", "struct Plain;"]));
}

/// A name that merely contains one of the identifiers is not a reference:
/// `timeframe` ends in `eframe`, and a substring test charged every file
/// that names a timeframe as UI code.
#[test]
fn an_identifier_inside_a_longer_word_is_not_the_ui_library() {
    assert!(!names_ui(&["let timeframe = Timeframe::M1;"]));
    assert!(!names_ui(&["fn set_regui() {}"]));
    assert!(names_ui(&["let x = (egui::Pos2::ZERO, 1);"]));
}

/// One list and one matcher: every entry the headless guard forbids as the
/// UI toolkit makes a file UI code here, and no other entry does. A UI crate
/// added to that list is then UI code to both guards, with no edit here.
#[test]
fn the_ui_library_is_exactly_the_headless_guards_ui_toolkit() {
    for forbidden in crate::headless::FORBIDDEN {
        let line = format!("let x = {}::Thing;", forbidden.identifiers.join("::"));
        assert_eq!(
            names_ui(&[line.as_str()]),
            forbidden.because == crate::headless::UI_TOOLKIT,
            "{}",
            forbidden.name
        );
    }
}

/// A `//` inside a string is not a comment, so a name after it still counts.
#[test]
fn a_comment_marker_inside_a_string_does_not_hide_a_later_name() {
    assert!(names_ui(&[
        "let u = \"http://x\"; let c = egui::Color32::RED;"
    ]));
}

/// A comment is not a reference to the library. Were it one, `// egui` at
/// the top of a file would take every line in it off the books.
#[test]
fn a_comment_naming_the_ui_library_does_not_make_a_file_ui_code() {
    assert!(!names_ui(&[
        "//! Painted with egui elsewhere.",
        "fn ship() {}"
    ]));
    assert!(!names_ui(&["    // egui would draw this", "fn ship() {}"]));
    assert!(!names_ui(&["/// See eframe.", "fn ship() {}"]));
    assert!(!names_ui(&["fn ship() {} // egui", "struct Plain;"]));
}

#[test]
fn a_tree_at_its_ceiling_is_clean_and_ui_files_cost_nothing() {
    let root = tree(
        &[("chart.rs", UI_FILE.to_owned()), ("free.rs", ui_free(10))],
        10,
        "",
    );
    assert_eq!(check(&root), Vec::new());
    assert_eq!(measured(&root), Ok(10));
}

/// Issue #443's A1, as a fixture: a new UI-free production file fails the
/// ratchet, and the same tree passes again once as many UI-free lines leave
/// another file. The edit-time surface says what the whole-tree one says.
#[test]
fn a_new_ui_free_file_fails_until_as_many_lines_leave_another() {
    let root = tree(
        &[("chart.rs", UI_FILE.to_owned()), ("free.rs", ui_free(10))],
        10,
        "",
    );
    write(&root, "account/new.rs", &ui_free(4));

    let findings = check(&root);
    let found = lines(&findings);
    assert!(found.contains("crates/ui-egui: 14"), "{found}");
    assert!(found.contains("ceiling 10 (+4)"), "{found}");
    assert_eq!(findings[0].remedy, REMEDY);
    assert_eq!(
        check_file(&root, "crates/ui-egui/src/account/new.rs"),
        findings
    );

    write(&root, "free.rs", &ui_free(6));
    assert_eq!(check(&root), Vec::new());
}

/// A file with no UI line is charged whole: the day its last UI line goes,
/// every line in it is portable, and the total says so.
#[test]
fn a_file_that_drops_its_last_ui_line_is_charged_whole() {
    let root = tree(&[("chart.rs", UI_FILE.to_owned())], 0, "");
    assert_eq!(check(&root), Vec::new());
    write(&root, "chart.rs", "pub fn draw() {}\npub fn label() {}\n");
    let found = lines(&check(&root));
    assert!(found.contains("crates/ui-egui: 2"), "{found}");
}

#[test]
fn test_items_are_not_production_lines() {
    let source = format!(
        "{}#[cfg(test)]\nmod tests {{\n    fn a() {{}}\n    fn b() {{}}\n}}\n",
        ui_free(3)
    );
    let root = tree(&[("free.rs", source)], 3, "");
    assert_eq!(measured(&root), Ok(3));
    assert_eq!(check(&root), Vec::new());
}

/// The UI test is over production source too: a UI name only a test module
/// carries does not make the file UI code.
#[test]
fn a_ui_name_inside_a_test_module_does_not_make_a_file_ui_code() {
    let source = format!(
        "{}#[cfg(test)]\nmod tests {{\n    use eframe::egui;\n}}\n",
        ui_free(3)
    );
    let root = tree(&[("free.rs", source)], 3, "");
    assert_eq!(measured(&root), Ok(3));
}

#[test]
fn a_file_outside_the_app_source_is_not_counted() {
    let root = tree(&[("free.rs", ui_free(2))], 2, "");
    fs::create_dir_all(root.join("crates/ui-egui/tests")).expect("tests dir");
    fs::write(root.join("crates/ui-egui/tests/it.rs"), ui_free(50)).expect("test file");
    fs::create_dir_all(root.join("crates/engine/src")).expect("engine dir");
    fs::write(root.join("crates/engine/src/lib.rs"), ui_free(50)).expect("engine file");
    assert_eq!(measured(&root), Ok(2));
    assert_eq!(check(&root), Vec::new());
}

#[test]
fn an_exempt_file_is_not_charged() {
    let root = tree(
        &[("scratch.rs", ui_free(30)), ("free.rs", ui_free(2))],
        2,
        "# comment\n!exempt crates/ui-egui/src/scratch.rs test scratch directories, required by the scratch guard\n",
    );
    assert_eq!(measured(&root), Ok(2));
    assert_eq!(check(&root), Vec::new());
}

#[test]
fn an_exemption_without_a_reason_is_a_finding() {
    let root = tree(
        &[("scratch.rs", ui_free(3))],
        0,
        "!exempt crates/ui-egui/src/scratch.rs\n",
    );
    let findings = check(&root);
    let found = lines(&findings);
    assert!(found.contains("ui-free-baseline.txt:1"), "{found}");
    assert!(found.contains("no reason"), "{found}");
    assert_eq!(findings[0].remedy, EXEMPTION_REMEDY);
    // A malformed line exempts nothing, so a typo cannot widen the list.
    assert!(found.contains("crates/ui-egui: 3"), "{found}");
}

/// An exemption written without its directive is not quietly dropped: the
/// ratchet reads it as a malformed entry, and nothing is checked until it is
/// fixed.
#[test]
fn an_exemption_without_its_directive_is_a_malformed_baseline() {
    let bare = "crates/ui-egui/src/scratch.rs test scratch\n";
    let root = tree(&[("scratch.rs", ui_free(3))], 0, bare);
    let findings = check(&root);
    assert_eq!(findings.len(), 1, "{}", lines(&findings));
    assert_eq!(findings[0].remedy, BASELINE_REMEDY);
}

#[test]
fn an_exemption_outside_the_app_source_is_a_finding() {
    let root = tree(
        &[],
        0,
        "!exempt crates/engine/src/lib.rs headless by construction\n",
    );
    let found = lines(&check(&root));
    assert!(found.contains("not under crates/ui-egui/src/"), "{found}");
}

#[test]
fn an_exemption_listed_twice_is_a_finding() {
    let root = tree(
        &[("scratch.rs", ui_free(3))],
        0,
        "!exempt crates/ui-egui/src/scratch.rs one\n!exempt crates/ui-egui/src/scratch.rs two\n",
    );
    let found = lines(&check(&root));
    assert!(found.contains("already exempt on line 1"), "{found}");
}

/// An exemption nobody prunes is a permission granted to code that is gone,
/// which the next author reads as precedent.
#[test]
fn an_exemption_for_a_file_that_is_gone_is_stale() {
    let root = tree(
        &[],
        0,
        "!exempt crates/ui-egui/src/gone.rs was wiring once\n",
    );
    let found = lines(&check(&root));
    assert!(found.contains("crates/ui-egui/src/gone.rs"), "{found}");
    assert!(found.contains("delete the line"), "{found}");
}

#[test]
fn an_exemption_for_a_file_charged_nothing_is_stale() {
    let root = tree(
        &[("chart.rs", UI_FILE.to_owned())],
        0,
        "!exempt crates/ui-egui/src/chart.rs wiring\n",
    );
    let found = lines(&check(&root));
    assert!(found.contains("is charged nothing"), "{found}");
}

/// What `source` followed by `padding` UI-free one-line functions is charged.
fn charged_with(source: &str, padding: usize) -> usize {
    let text = format!("{source}{}", ui_free(padding));
    charged(&text.lines().collect::<Vec<_>>())
}

/// One signature taking a toolkit type no longer takes the rest of the file
/// off the books: below the density cut only that item is UI.
#[test]
fn a_file_naming_the_toolkit_once_in_three_hundred_lines_is_charged_for_its_other_items() {
    let rect = "fn rect() -> egui::Rect {\n    unreachable!()\n}\n";
    let root = tree(&[("seam.rs", format!("{rect}{}", ui_free(297)))], 297, "");
    assert_eq!(measured(&root), Ok(297));
    assert_eq!(check(&root), Vec::new());
}

/// `ui_lines * DENSITY < production_lines` is charged per item; at the cut,
/// nothing.
#[test]
fn the_density_cut_is_one_ui_line_per_hundred() {
    let one = "fn paint(ui: &mut egui::Ui) {}\n";
    assert_eq!(DENSITY, 100);
    assert_eq!(charged_with(one, DENSITY - 1), 0);
    assert_eq!(charged_with(one, DENSITY), DENSITY);
}

#[test]
fn a_name_imported_from_the_toolkit_is_a_ui_name() {
    for (import, name) in [
        ("use eframe::egui::{self, Rect};\n", "Rect"),
        ("use eframe::egui::{\n    self,\n    Rect as R,\n};\n", "R"),
    ] {
        let users = format!("fn f(r: {name}) {{}}\n").repeat(200);
        assert_eq!(charged_with(&format!("{import}{users}"), 0), 0, "{import}");
    }
    // `_` binds nothing, so the file is charged for all but the import.
    let unnamed = format!("use egui::Rect as _;\n{}", "fn f(r: Rect) {}\n".repeat(200));
    assert_eq!(charged_with(&unnamed, 0), 200);
}

/// An inherent impl's header and closing brace are one unit and each member
/// another, so the one painting method is UI and the other four are not.
#[test]
fn an_impl_member_is_its_own_unit() {
    let block = "impl Plain {\n    fn a() {}\n\n    /// Paints.\n    fn paint(\n        ui: &mut egui::Ui,\n    ) {\n        ui.label(\"x\");\n    }\n    fn b() {}\n    fn c() {\n        let _ = 1;\n    }\n    fn d() {}\n}\n";
    // 15 block lines; the painting member is its blank, doc and 5 own lines.
    assert_eq!(charged_with(block, 300), 300 + 15 - 7);
}

/// Where one UI unit starts and ends: each row is a source, the UI-free
/// one-line functions after it, and what the whole is charged.
#[test]
fn a_unit_naming_the_ui_is_charged_nothing_and_the_rest_in_full() {
    let rows: &[(&str, &str, usize, usize)] = &[
        (
            "a_ui_dense_file_costs_nothing",
            &"fn paint(ui: &mut egui::Ui) {}\n".repeat(5),
            45,
            0,
        ),
        (
            "a_glob_import_makes_every_line_ui",
            "use egui::*;\n",
            500,
            0,
        ),
        (
            "an_impl_whose_header_names_the_toolkit_is_ui_whole",
            "impl egui::Widget for Plain {\n    fn ui(self) {}\n\n    fn other() {}\n}\n",
            600,
            600,
        ),
        (
            "doc_comments_and_attributes_belong_to_the_item_below",
            "/// Paints.\n#[inline]\n// why\nfn paint(ui: &mut egui::Ui) {}\n",
            400,
            400,
        ),
        (
            "a_where_clause_at_column_zero_continues_the_item",
            "fn paint<T>(\n    ui: &mut egui::Ui,\n    t: T,\n) -> T\nwhere\n    T: Copy,\n{\n    t\n}\n",
            400,
            400,
        ),
        (
            "a_column_zero_generic_closer_continues_the_item",
            "fn paint<\n    T: Copy,\n>(\n    ui: &mut egui::Ui,\n    t: T,\n) -> T {\n    t\n}\n",
            400,
            400,
        ),
        (
            "a_use_like_string_line_with_non_ascii_text_is_not_a_use",
            "const HELP: &str = \"Press X to\nuse the \u{2014} tool\";\n",
            0,
            2,
        ),
    ];
    for (name, source, padding, expected) in rows {
        assert_eq!(charged_with(source, *padding), *expected, "{name}");
    }
}

#[test]
fn a_missing_baseline_is_a_finding_and_no_measurement() {
    let root = tree(&[("free.rs", ui_free(2))], 2, "");
    fs::remove_file(root.join(BASELINE_FILE)).expect("baseline removable");
    assert!(!check(&root).is_empty());
    assert!(measured(&root).is_err());
}

#[test]
fn a_raise_nobody_paid_for_is_over_budget() {
    let root = tree(&[("free.rs", ui_free(14))], 10, "");
    write_baseline(&root, 14, 10);
    let found = lines(&check(&root));
    assert!(
        found.contains("total is 14, over the !budget of 10"),
        "{found}"
    );
}

#[test]
fn a_total_far_below_its_ceiling_asks_for_tighten_and_tighten_lowers_both() {
    let root = tree(&[("free.rs", ui_free(10))], 10 + SLACK + 1, "");
    let found = lines(&check(&root));
    assert!(found.contains("tighten the entry to 10"), "{found}");

    let applied = tighten(&root).expect("tighten runs");
    assert_eq!(applied.len(), 2, "{applied:?}");
    let recorded = POLICY.baseline(&root).expect("parses");
    assert_eq!(recorded.entry(ENTRY).map(|entry| entry.ceiling), Some(10));
    assert_eq!(recorded.budget.map(|budget| budget.allowed), Some(10));
    assert_eq!(check(&root), Vec::new());
}

/// An entry lowered by hand leaves the budget behind; the finding sends the
/// author to `--tighten`, not to the over-ceiling remedy.
#[test]
fn a_budget_left_far_above_the_entry_asks_to_follow_it_down() {
    let root = tree(&[("free.rs", ui_free(10))], 10, "");
    write_baseline(&root, 10, 10 + SLACK + 1);
    let findings = check(&root);
    assert_eq!(findings.len(), 1, "{}", lines(&findings));
    assert_eq!(findings[0].remedy, BUDGET_SLACK_REMEDY);
}

#[test]
fn a_baseline_that_does_not_parse_says_so_rather_than_passing() {
    let root = tree(&[("free.rs", ui_free(10))], 10, "");
    fs::write(
        root.join(BASELINE_FILE),
        "!budget 10\ncrates/ui-egui lots\n",
    )
    .expect("writable");
    let findings = check(&root);
    assert_eq!(findings.len(), 1, "{}", lines(&findings));
    assert_eq!(findings[0].remedy, BASELINE_REMEDY);
}

#[test]
fn a_total_within_the_slack_needs_no_tightening() {
    let root = tree(&[("free.rs", ui_free(10))], 10 + SLACK, "");
    assert_eq!(check(&root), Vec::new());
}

#[test]
fn tighten_never_raises_the_ceiling() {
    let root = tree(&[("free.rs", ui_free(10))], 5, "");
    assert_eq!(tighten(&root).expect("tightens"), Vec::<String>::new());
    let text = fs::read_to_string(root.join(BASELINE_FILE)).expect("baseline readable");
    assert!(text.contains("crates/ui-egui 5"), "{text}");
}

/// A tree whose app source cannot be walked has no total, and a partial
/// walk is the flattering number: tightening on it would write a ceiling
/// the real tree is already over.
#[test]
fn a_tree_without_app_source_has_no_measurement_and_tightens_nothing() {
    let root = tree(&[], 7 + SLACK + 1, "");
    fs::remove_dir_all(root.join("crates/ui-egui")).expect("app removable");
    assert!(measured(&root).is_err());
    let findings = check(&root);
    assert_eq!(findings.len(), 1, "{}", lines(&findings));
    assert_eq!(findings[0].remedy, UNMEASURED_REMEDY);
    assert!(tighten(&root).is_err());
    let text = fs::read_to_string(root.join(BASELINE_FILE)).expect("baseline readable");
    assert!(
        text.contains(&format!("crates/ui-egui {}", 7 + SLACK + 1)),
        "{text}"
    );
}

/// A source that does not decode carries no line count, so dropping it would
/// shrink the total — and `--tighten` would then write a ceiling the real
/// tree is already over. It is a measurement failure, never a smaller sum.
#[test]
fn a_source_that_does_not_decode_has_no_measurement_and_tightens_nothing() {
    let root = tree(&[("free.rs", ui_free(10))], 10 + SLACK + 1, "");
    fs::write(
        root.join("crates/ui-egui/src/bad.rs"),
        [0x66, 0x6e, 0xff, 0xfe],
    )
    .expect("writable");
    let unmeasured = measured(&root).expect_err("an undecodable source is not measured");
    assert!(
        unmeasured
            .missed
            .iter()
            .any(|line| line.contains("crates/ui-egui/src/bad.rs")),
        "{unmeasured}"
    );
    let findings = check(&root);
    assert_eq!(findings.len(), 1, "{}", lines(&findings));
    assert_eq!(findings[0].remedy, UNMEASURED_REMEDY);
    assert!(tighten(&root).is_err());
    let text = fs::read_to_string(root.join(BASELINE_FILE)).expect("baseline readable");
    assert!(
        text.contains(&format!("crates/ui-egui {}", 10 + SLACK + 1)),
        "{text}"
    );
}

#[test]
fn only_app_source_and_the_baseline_trigger_the_edit_time_check() {
    let root = tree(&[("free.rs", ui_free(4))], 2, "");
    assert!(!check_file(&root, "crates/ui-egui/src/free.rs").is_empty());
    assert!(!check_file(&root, BASELINE_FILE).is_empty());
    assert!(check_file(&root, "crates/engine/src/lib.rs").is_empty());
    assert!(check_file(&root, "crates/ui-egui/tests/it.rs").is_empty());
    assert!(check_file(&root, "docs/notes.md").is_empty());
}
