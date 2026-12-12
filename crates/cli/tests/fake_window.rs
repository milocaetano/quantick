//! The control-handlers fake window is reachable from another crate's tests.

use quantick_control_handlers::test_support::FakeWindow;

#[test]
fn a_dev_dependency_builds_the_fake_window() {
    let window = FakeWindow::new(Vec::new());
    assert!(window.tabs.is_empty());
}
