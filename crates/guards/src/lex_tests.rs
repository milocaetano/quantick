use super::*;

#[test]
fn test_files_are_tests_directories_and_sidecars() {
    assert!(is_test_file("crates/ui-egui/tests/flow.rs"));
    assert!(is_test_file("crates/ui-egui/src/pane/tests.rs"));
    assert!(is_test_file("crates/ui-egui/src/view_tests.rs"));
    assert!(is_test_file("crates/ui-egui/src/pane_tests/draw.rs"));
    assert!(!is_test_file("crates/ui-egui/src/testsuite.rs"));
}

#[test]
fn a_test_field_or_argument_does_not_hide_what_follows_it() {
    let source = "\
pub struct Access {
    #[cfg(test)]
    observed: usize,
}
fn after_field() {}
fn build() {
    launch(
        #[cfg(test)]
        toolrail,
    );
}
fn after_argument() {}
#[cfg(test)]
mod tests { fn hidden() {} }
";
    let production = String::from_utf8(production(source)).unwrap();
    assert!(production.contains("fn after_field"));
    assert!(production.contains("fn after_argument"));
    assert!(production.contains("observed"));
    assert!(!production.contains("hidden"));
}
