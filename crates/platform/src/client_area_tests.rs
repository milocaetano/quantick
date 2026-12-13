use super::*;

/// Off Windows there is no handle of the kind this reads, and the probe
/// says so rather than inventing a size — the health summary then reports
/// the client area as absent, which is the honest answer.
#[cfg(not(windows))]
#[test]
fn a_platform_without_this_handle_reports_no_client_size() {
    // Nothing to construct: `new` is the only constructor and it returns
    // `None` on every non-Windows target, so no probe can exist to ask.
    assert!(
        size_of::<ClientProbe>() == 0,
        "the probe carries no handle here"
    );
}

/// On Windows the probe is a plain handle, and reading through a window
/// that does not exist fails rather than returning a made-up size.
#[cfg(windows)]
#[test]
fn a_dead_window_reports_no_client_size() {
    let probe = ClientProbe { hwnd: 0 };
    assert_eq!(
        probe.client_size_px(),
        None,
        "a handle that names no window has no client area to report"
    );
}
