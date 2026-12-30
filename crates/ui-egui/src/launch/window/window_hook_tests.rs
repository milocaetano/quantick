use super::*;
use crate::launch::LaunchConfig;
use crate::panel_test_support::TestPass as _;
use std::ffi::OsString;

#[test]
fn a_requested_size_wins_over_the_saved_one_and_maximize_waits_for_a_frame() {
    let mut values = std::collections::BTreeMap::from([
        ("QUANTICK_WINDOW_SIZE", OsString::from("1x1")),
        ("QUANTICK_WINDOW_MAXIMIZED", OsString::from("1")),
    ]);
    let launch = LaunchConfig::capture(|name| values.get(name).cloned());
    values.clear();
    assert_eq!(launch.window_size(Some([1200.0, 800.0])), [1.0, 1.0]);
    assert_eq!(launch.window_size(None), [1.0, 1.0]);
    let mut window = WindowStartupState::from(launch.window);
    let ctx = egui::Context::default();
    for expected in [1, 0] {
        let output = ctx.test_pass(egui::RawInput::default(), |ctx| window.apply(ctx));
        let count = output
            .viewport_output
            .values()
            .flat_map(|viewport| &viewport.commands)
            .filter(|command| matches!(command, egui::ViewportCommand::Maximized(true)))
            .count();
        assert_eq!(count, expected);
    }
}

#[test]
fn absent_and_invalid_values_keep_the_saved_size_and_no_maximize() {
    for raw in [None, Some(""), Some("true"), Some(" 1 ")] {
        let launch = LaunchConfig::capture(|_| raw.map(OsString::from));
        assert_eq!(launch.window_size(Some([900.0, 700.0])), [900.0, 700.0]);
        assert_eq!(
            launch.window_size(None),
            quantick_stores::launch_env::DEFAULT_WINDOW_PX
        );
        assert!(!launch.window.maximize());
    }
}

#[cfg(windows)]
#[test]
fn a_non_unicode_size_opens_at_the_default() {
    use std::os::windows::ffi::OsStringExt;
    let invalid = OsString::from_wide(&[0xD800]);
    let launch =
        LaunchConfig::capture(|name| (name == "QUANTICK_WINDOW_SIZE").then(|| invalid.clone()));
    assert_eq!(
        launch.window_size(None),
        quantick_stores::launch_env::DEFAULT_WINDOW_PX
    );
}
