use super::*;

fn edges(pairs: &[(&str, &str)]) -> BTreeMap<String, BTreeSet<(String, String)>> {
    let mut map: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
    for (from, to) in pairs {
        map.entry((*from).to_owned()).or_default();
        map.entry((*to).to_owned()).or_default();
        map.entry((*from).to_owned())
            .or_default()
            .insert(((*to).to_owned(), format!("{from}.rs")));
    }
    map
}

/// A folded crate keeps its own module graph: a cycle between two of
/// its submodules is found, whether a sibling is named through
/// `crate::wire::` or `super::`.
#[test]
fn a_cycle_inside_a_folded_module_is_found() {
    let file = |path: &str, source: &str| (path.to_owned(), source.to_owned());
    let files = [
        file("wire.rs", "pub mod a;\npub mod b;\n"),
        file("wire/a.rs", "use crate::wire::b::B;\npub struct A;\n"),
        file("wire/b.rs", "use super::a::A;\npub struct B;\n"),
        file("wire/c.rs", "use crate::a::Host;\npub struct C;\n"),
        file("a.rs", "pub struct Host;\n"),
    ];
    let found = components(&folded_edges(&files, "crates/host", "wire"));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].modules, vec!["wire::a", "wire::b"]);
    assert!(components(&module_edges(&files, "crates/host/src")).is_empty());
}

/// The defect PR #282 landed, in miniature: two modules importing each
/// other. This is the case the guard exists for, and it must be a
/// finding rather than a pass.
#[test]
fn a_two_module_cycle_is_found() {
    let found = components(&edges(&[
        ("paper_report", "paper_trading"),
        ("paper_trading", "paper_report"),
    ]));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].modules, vec!["paper_report", "paper_trading"]);
    assert_eq!(
        found[0].edges,
        vec![
            "paper_report -> paper_trading  (paper_report.rs)",
            "paper_trading -> paper_report  (paper_trading.rs)",
        ]
    );
}

/// Twenty-one files in the `app` crate name `crate::app`, and they are
/// one edge, not twenty-one findings. The count still says so, because
/// a line reading like the only site would send an author to fix one
/// file and call the cycle broken.
#[test]
fn many_files_on_one_edge_collapse_to_one_line() {
    let mut map = edges(&[("control", "app"), ("app", "control")]);
    for file in ["control/gateway.rs", "control/trade.rs"] {
        map.get_mut("control")
            .expect("control")
            .insert(("app".to_owned(), file.to_owned()));
    }
    let found = components(&map);
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].edges,
        vec![
            "app -> control  (app.rs)",
            "control -> app  (control.rs, and 2 more)",
        ]
    );
}

/// The shape this branch left behind: one module below two others,
/// imported by both, importing neither. It must be clean, or the fix
/// the guard recommends would itself be a finding.
#[test]
fn a_shared_module_below_two_others_is_not_a_cycle() {
    let found = components(&edges(&[
        ("paper_report", "paper_chrome"),
        ("paper_trading", "paper_chrome"),
        ("paper_trading", "paper_report"),
    ]));
    assert!(found.is_empty(), "{found:?}");
}

/// Three modules closing a loop the long way round — the
/// `app`/`surfaces`/`control` shape. A guard that only looked at pairs
/// would call this clean.
#[test]
fn a_cycle_through_a_third_module_is_found() {
    let found = components(&edges(&[
        ("app", "surfaces"),
        ("surfaces", "control"),
        ("control", "app"),
    ]));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].modules, vec!["app", "control", "surfaces"]);
}

/// Two independent cycles in one crate count as two, not one: the
/// verdict number is what a reviewer reads to know how much is left
/// to untangle.
#[test]
fn independent_cycles_are_counted_separately() {
    let found = components(&edges(&[
        ("a", "b"),
        ("b", "a"),
        ("c", "d"),
        ("d", "c"),
        ("a", "c"),
    ]));
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].modules, vec!["a", "b"]);
    assert_eq!(found[1].modules, vec!["c", "d"]);
}

/// An edge to something the crate has no module for — a re-export of a
/// dependency, say — is not an edge inside the crate.
#[test]
fn an_edge_to_an_unknown_module_is_dropped() {
    let mut map = edges(&[("a", "b"), ("b", "a")]);
    map.get_mut("a")
        .expect("a")
        .insert(("nowhere".to_owned(), "a.rs".to_owned()));
    let found = components(&map);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].modules, vec!["a", "b"]);
}

#[test]
fn a_plain_import_names_one_module() {
    assert_eq!(use_targets("use crate::pane::Pane;\n"), vec!["pane"]);
}

/// The grouped form `control/session.rs` uses. A scan that only read
/// the first segment after `crate::` would see no edge here at all,
/// and the `app`/`surfaces`/`control` cycle would go unreported.
#[test]
fn a_grouped_import_names_every_module_in_the_group() {
    assert_eq!(
        use_targets("use crate::{app::QuantickApp, paper_chrome::PositionSummary, tab::Tab};\n"),
        vec!["app", "paper_chrome", "tab"]
    );
}

/// A nested group names items, not modules: only the head counts.
#[test]
fn a_nested_group_does_not_promote_items_to_modules() {
    assert_eq!(
        use_targets("use crate::{drawings::{Drawing, Kind}, theme};\n"),
        vec!["drawings", "theme"]
    );
}

#[test]
fn a_use_tree_may_span_lines() {
    assert_eq!(
        use_targets("use crate::paper_chrome::{\n    caption,\n    pill_toggle,\n};\n"),
        vec!["paper_chrome"]
    );
}

#[test]
fn a_re_export_is_an_edge_like_any_other() {
    assert_eq!(
        use_targets("pub(crate) use crate::paper_report::{HistoryRow, LedgerScope};\n"),
        vec!["paper_report"]
    );
}

/// The false positive that would have made the guard untrustworthy on
/// its first run: this crate's own doc comments link their siblings
/// with `crate::` paths, and none of them is a dependency.
#[test]
fn a_crate_path_in_prose_is_not_an_edge() {
    let source = "//! See [`size`](crate::size) — it does not `use crate::size` here.\n\
                      /// The remedy mentions crate::ratchet too.\n\
                      let name = \"use crate::pane\";\n";
    assert!(use_targets(source).is_empty(), "{:?}", use_targets(source));
}

/// The false negative round 2 of the review found: a second statement
/// beside the first was never read, and a missed edge is a missed
/// cycle — the one way this guard may not be wrong.
#[test]
fn two_statements_on_one_line_are_two_edges() {
    assert_eq!(
        use_targets(
            "use crate::a::X; use crate::b::Y;
"
        ),
        vec!["a", "b"]
    );
}

/// And the hole that reading past the first  would have opened if
/// comments were not cut first.
#[test]
fn a_comment_beside_a_use_names_no_module() {
    assert_eq!(
        use_targets(
            "use crate::a::X; // like use crate::b::Y;
"
        ),
        vec!["a"]
    );
}

#[test]
fn a_comment_inside_a_use_tree_names_no_module() {
    assert_eq!(
        use_targets(
            "use crate::{
    a, // b, c
    d,
};
"
        ),
        vec!["a", "d"]
    );
}

#[test]
fn a_renamed_import_still_names_its_module() {
    assert_eq!(use_targets("use crate::theme as colours;\n"), vec!["theme"]);
}

#[test]
fn the_crate_root_is_not_a_module() {
    assert_eq!(module_of("lib.rs"), None);
    assert_eq!(module_of("main.rs"), None);
}

#[test]
fn a_nested_file_belongs_to_its_top_level_module() {
    assert_eq!(module_of("control/gateway.rs").as_deref(), Some("control"));
    assert_eq!(module_of("pane.rs").as_deref(), Some("pane"));
    assert_eq!(
        module_of("surfaces/drawing_chrome/mod.rs").as_deref(),
        Some("surfaces")
    );
}

/// Test trees are not measured, in both spellings this repo uses.
#[test]
fn test_trees_are_not_measured() {
    assert_eq!(module_of("app/tests/mod.rs"), None);
    assert_eq!(module_of("app/tests/paper_trading_tests.rs"), None);
    assert_eq!(module_of("resample_tests.rs"), None);
    assert_eq!(module_of("toolbar/tests.rs"), None);
}

/// The hook and the suite must say the same thing about the same
/// crate. The size guard pins this too, and the failure it forbids is
/// the worst one a guard has: an author edits, is told nothing, and
/// finds the violation in CI.
#[test]
fn check_file_agrees_with_the_whole_repo_scan() {
    let root = crate::workspace_root();
    let scan = check(&root);
    let whole: Vec<&str> = scan.iter().map(|f| f.line.as_str()).collect();
    for crate_path in measure(&root).cycles.into_keys() {
        let source = ["src/lib.rs", "src/main.rs"]
            .into_iter()
            .map(|tail| format!("{crate_path}/{tail}"))
            .find(|candidate| root.join(candidate).is_file())
            .unwrap_or_else(|| panic!("{crate_path} has a crate root"));
        let single = check_file(&root, &source);
        let prefix = format!("  {crate_path}: ");
        assert_eq!(
            single
                .iter()
                .filter(|f| f.line.starts_with(&prefix))
                .count(),
            whole.iter().filter(|l| l.starts_with(&prefix)).count(),
            "the two surfaces disagree about whether {crate_path} has a verdict"
        );
        for finding in &single {
            assert!(
                whole.contains(&finding.line.as_str()),
                "the hook reports `{}` for {crate_path} and the scan does not",
                finding.line
            );
        }
    }
}

#[test]
fn only_rust_sources_inside_a_crate_are_routed_to_a_crate() {
    assert_eq!(
        crate_of("crates/ui-egui/src/pane.rs").as_deref(),
        Some("ui-egui")
    );
    assert_eq!(
        crate_of("crates/guards/src/cycle.rs").as_deref(),
        Some("guards")
    );
    assert_eq!(crate_of("crates/ui-egui/Cargo.toml"), None);
    assert_eq!(crate_of("crates/ui-egui/tests/guards.rs"), None);
    assert_eq!(crate_of("docs/README.md"), None);
}
