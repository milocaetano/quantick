use super::*;
use crate::scratch_dir::ScratchDir;

#[test]
fn every_production_occurrence_counts_and_comments_strings_and_tests_do_not() {
    let source = "\
use quantick_control_handlers::scene::walk;
// quantick_control_handlers::old
const TEXT: &str = \"quantick_control_handlers\";
fn f() { quantick_control_handlers::a(); quantick_control_handlers::b(); }
fn g() { my_quantick_control_handlers(); }
#[cfg(test)]
mod tests { use quantick_control_handlers::x; }
";
    assert_eq!(mentions_of(source), 3);
}

fn tree(app: &str, baseline: &str) -> ScratchDir {
    let root = ScratchDir::new("ui-handler-mentions");
    fs::create_dir_all(root.join("crates/ui-egui/src/app/tests")).unwrap();
    fs::write(root.join("crates/ui-egui/src/app.rs"), app).unwrap();
    fs::write(
        root.join("crates/ui-egui/src/app/tests/app_tests.rs"),
        "use quantick_control_handlers::x;\n",
    )
    .unwrap();
    crate::guard_manifest::write_section(root.path(), POLICY.baseline_file, LABEL, baseline)
        .unwrap();
    root
}

const AT_ONE: &str = "ui-handler-mentions 1\n";
const ONE: &str = "use quantick_control_handlers::a;\n";

#[test]
fn the_ceiling_holds_and_a_new_mention_fails_naming_ui_command() {
    let root = tree(ONE, AT_ONE);
    assert_eq!(measured(&root).unwrap(), 1);
    assert!(check(&root).is_empty());
    fs::write(
        root.join("crates/ui-egui/src/app.rs"),
        format!("{ONE}use quantick_control_handlers::b;\n"),
    )
    .unwrap();
    let findings = check_file(&root, "crates/ui-egui/src/app.rs");
    assert_eq!(findings.len(), 1);
    assert!(findings[0].remedy.contains("UiCommand"));
    assert!(check_file(&root, "crates/chart/src/lib.rs").is_empty());
}

#[test]
fn a_fall_asks_for_tighten_and_tighten_writes_it() {
    let root = tree("", AT_ONE);
    assert!(check(&root).iter().any(|f| f.line.contains("tighten")));
    tighten(&root).unwrap();
    assert!(check(&root).is_empty());
}
