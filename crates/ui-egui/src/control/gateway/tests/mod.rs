//! Discovery as a client meets this window before any gateway is enabled.
//! It stays beside the window rather than the seat: it is the local client's
//! discovery, read from this crate's scratch folder, and the seat's own tests
//! live with the seat in `quantick-shell-runtime`.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use quantick_control::error::codes;

/// A directory that does not exist yet — the only caller asserts exactly
/// that — inside this thread's own scratch folder, which is removed when
/// the thread ends whether or not anything ever created it.
fn unique_test_directory(name: &str) -> PathBuf {
    static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(1);
    crate::scratch::thread_dir("control-gateway").join(format!(
        "{name}-{}",
        NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
    ))
}

#[test]
fn empty_discovery_returns_a_next_step_without_creating_or_starting_anything() {
    let directory = unique_test_directory("empty-discovery");
    assert!(!directory.exists());

    let discovery = quantick_control_local::client::discover_in(
        &directory,
        &quantick_control_local::client::ConnectOptions::observer(
            "gateway unit test",
            "0.0.0",
            BTreeSet::new(),
        ),
    )
    .unwrap();
    assert!(discovery.clients.is_empty());
    assert!(discovery.issues.is_empty());
    assert!(!discovery.next_steps.is_empty());
    assert!(!directory.exists());

    let error = discovery.select(None).unwrap_err();
    assert_eq!(error.code.as_str(), codes::INSTANCE_GONE);
    assert!(!error.context.next_steps.is_empty());
    assert!(!directory.exists());
}

#[test]
fn a_closed_door_drops_what_came_through_it() {
    crate::control::new_access().assert_a_closed_door_drops_what_came_through_it();
}
