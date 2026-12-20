use super::*;

#[test]
fn test_files_are_tests_directories_and_sidecars() {
    assert!(is_test_file("crates/ui-egui/tests/flow.rs"));
    assert!(is_test_file("crates/ui-egui/src/pane/tests.rs"));
    assert!(is_test_file("crates/ui-egui/src/view_tests.rs"));
    assert!(is_test_file("crates/ui-egui/src/pane_tests/draw.rs"));
    assert!(!is_test_file("crates/ui-egui/src/testsuite.rs"));
}
