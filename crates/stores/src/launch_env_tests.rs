use super::*;

#[test]
fn captured_inputs_survive_changes_to_the_lookup_source() {
    let mut values = std::collections::BTreeMap::from([
        ("QUANTICK_LOG_FORMAT", OsString::from("JSON")),
        ("QUANTICK_CONFIG", OsString::from("feeds.toml")),
        ("QUANTICK_DEFAULT_SYMBOL", OsString::from("BTC")),
        ("QUANTICK_BOOK_DEPTH", OsString::from("250")),
        ("QUANTICK_TRADES_DIR", OsString::from("journal")),
        ("QUANTICK_BUBBLES", OsString::from("bubbles.toml")),
    ]);
    let launch = LaunchEnv::capture(|name| values.get(name).cloned());
    values.clear();
    assert_eq!(launch.log_format, LogFormat::Json);
    assert_eq!(launch.config_path, Some(PathBuf::from("feeds.toml")));
    assert!(launch.names_market());
    assert_eq!(
        launch.selection().expect("unicode"),
        (None, Some("BTC".to_owned()))
    );
    assert_eq!(launch.book_depth.as_deref(), Some("250"));
    assert_eq!(launch.paths.trades_dir, Some(OsString::from("journal")));
    assert_eq!(launch.paths.bubbles, Some(OsString::from("bubbles.toml")));
    assert_eq!(launch.paths.replay_dir, None);
}

#[test]
fn absent_and_invalid_values_preserve_defaults() {
    for raw in [None, Some(""), Some("true"), Some(" 1 "), Some("JSON ")] {
        let launch = LaunchEnv::capture(|name| {
            (name == "QUANTICK_LOG_FORMAT")
                .then_some(raw)
                .flatten()
                .map(OsString::from)
        });
        assert_eq!(launch.log_format, LogFormat::Text, "{raw:?}");
        assert!(!launch.names_market(), "{raw:?}");
    }
    for (raw, access) in [
        ("1", ControlAccessLaunch::Observer),
        ("screenshot", ControlAccessLaunch::Screenshot),
        ("", ControlAccessLaunch::Off),
        ("0", ControlAccessLaunch::Off),
        (" 1", ControlAccessLaunch::Off),
        ("true", ControlAccessLaunch::Off),
        ("Screenshot", ControlAccessLaunch::Off),
        ("screenshot ", ControlAccessLaunch::Off),
    ] {
        let launch =
            LaunchEnv::capture(|name| (name == "QUANTICK_CONTROL_ACCESS").then(|| raw.into()));
        assert_eq!(
            launch.control_access, access,
            "QUANTICK_CONTROL_ACCESS={raw:?}"
        );
    }
    for raw in ["JSON", "json", "JsOn"] {
        let launch = LaunchEnv::capture(|name| (name == "QUANTICK_LOG_FORMAT").then(|| raw.into()));
        assert_eq!(launch.log_format, LogFormat::Json, "{raw}");
    }
}

#[cfg(windows)]
#[test]
fn invalid_unicode_is_ignored_or_refused_by_name() {
    use std::os::windows::ffi::OsStringExt;
    let invalid = OsString::from_wide(&[0xD800]);
    let launch = LaunchEnv::capture(|_| Some(invalid.clone()));
    assert_eq!(launch.log_format, LogFormat::Text);
    assert_eq!(launch.book_depth, None);
    assert!(matches!(
        launch.selection(),
        Err(StartupSelectionError::NonUnicode {
            variable: "QUANTICK_DEFAULT_FEED"
        })
    ));
}

/// The window drags to nothing, but a session closed on nothing must not
/// reopen on nothing: the restore path is the one place a floor survives,
/// and it is a recovery floor, not a layout one.
#[test]
fn a_saved_sliver_reopens_on_something_the_trader_can_grab() {
    assert_eq!(restore_size(Some([0.0, 0.0])), REOPEN_FLOOR_PX);
    assert_eq!(
        restore_size(Some([4.0, 900.0])),
        [REOPEN_FLOOR_PX[0], 900.0]
    );
    assert_eq!(restore_size(Some([1280.0, 720.0])), [1280.0, 720.0]);
    assert_eq!(restore_size(None), DEFAULT_WINDOW_PX);
}
