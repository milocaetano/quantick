use std::collections::BTreeSet;

use super::*;

/// The scratch directory comes back with the link: built as a temporary
/// it would be dropped — and removed — at the end of this expression,
/// leaving the link holding a path whose owner is gone, and anything the
/// link wrote there afterwards leaking exactly as before.
fn link(pinned: Option<InstanceId>) -> (crate::scratch::ScratchDir, LocalLink) {
    let directory = crate::scratch::ScratchDir::new("link");
    let link = LocalLink::new(
        ConnectOptions::observer("test", "0", BTreeSet::new()),
        Some(directory.path().to_path_buf()),
        pinned,
    );
    (directory, link)
}

#[test]
fn a_pin_wins_and_a_contradicting_id_is_refused() {
    let pinned = InstanceId::from_bytes([1; 16]);
    let (_directory, link) = link(Some(pinned.clone()));
    assert_eq!(link.wanted(None).unwrap(), Some(pinned.clone()));
    assert_eq!(link.wanted(Some(&pinned)).unwrap(), Some(pinned));
    let other = InstanceId::from_bytes([2; 16]);
    assert_eq!(
        link.wanted(Some(&other)).unwrap_err().code.as_str(),
        codes::INVALID_REQUEST
    );
}

#[test]
fn an_empty_directory_lists_nothing_with_a_next_step_and_starts_nothing() {
    let (_directory, mut link) = link(None);
    let directory = link.directory.clone().unwrap();
    let _ = std::fs::remove_dir_all(&directory);
    let instances = link.instances().unwrap();
    assert!(instances.instances.is_empty());
    assert!(!instances.next_steps.is_empty());
    assert!(
        !directory.exists(),
        "discovery must not create the directory"
    );
    let error = link
        .invoke(None, "control.describe", 1, serde_json::json!({}))
        .unwrap_err();
    assert_eq!(error.code.as_str(), codes::INSTANCE_GONE);
    assert!(!error.context.next_steps.is_empty());
}
