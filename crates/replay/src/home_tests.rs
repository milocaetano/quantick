use std::path::Path;

use super::*;

#[test]
fn a_stored_pick_wins_over_the_documents_home() {
    assert_eq!(
        chosen(Some("D:/tape"), Some(PathBuf::from("/docs/Quantick"))),
        PathBuf::from("D:/tape"),
    );
}

#[test]
fn no_pick_lands_under_the_documents_shelf() {
    assert_eq!(
        chosen(None, Some(PathBuf::from("/docs/Quantick"))),
        Path::new("/docs/Quantick").join("replay"),
    );
}

/// The old empty-string field must not resolve to the working directory:
/// that is how a download landed beside the executable and vanished from
/// the list that was supposed to show it.
#[test]
fn a_blank_stored_pick_is_no_pick() {
    assert_eq!(
        chosen(Some("   "), Some(PathBuf::from("/docs/Quantick"))),
        Path::new("/docs/Quantick").join("replay"),
    );
}

/// Tape is big and keeps coming. A synced documents folder would upload
/// every download and can tier an old session out to the cloud, which is a
/// replay that stalls fetching its own tape back.
#[test]
fn a_synced_documents_folder_sends_tape_to_the_home_folder_instead() {
    assert_eq!(
        tape_shelf(
            "Quantick",
            Some(PathBuf::from("/users/me/OneDrive/Documents")),
            Some(PathBuf::from("/users/me/OneDrive")),
            Some(PathBuf::from("/users/me")),
        ),
        Some(PathBuf::from("/users/me/Quantick")),
    );
}

/// An unsynced documents folder is exactly where a trader looks first.
#[test]
fn an_unsynced_documents_folder_keeps_the_recordings() {
    assert_eq!(
        tape_shelf(
            "Quantick",
            Some(PathBuf::from("/users/me/Documents")),
            Some(PathBuf::from("/users/me/OneDrive")),
            Some(PathBuf::from("/users/me")),
        ),
        Some(PathBuf::from("/users/me/Documents/Quantick")),
    );
}

/// No sync client at all: nothing to avoid.
#[test]
fn no_sync_client_keeps_the_documents_folder() {
    assert_eq!(
        tape_shelf(
            "Quantick",
            Some(PathBuf::from("/users/me/Documents")),
            None,
            None
        ),
        Some(PathBuf::from("/users/me/Documents/Quantick")),
    );
}

/// Synced documents and no home folder to fall back to: a real path the
/// trader can open beats a guess.
#[test]
fn a_synced_folder_with_nowhere_else_to_go_still_answers() {
    assert_eq!(
        tape_shelf(
            "Quantick",
            Some(PathBuf::from("/users/me/OneDrive/Documents")),
            Some(PathBuf::from("/users/me/OneDrive")),
            None,
        ),
        Some(PathBuf::from("/users/me/OneDrive/Documents/Quantick")),
    );
}

#[test]
fn no_documents_folder_falls_back_to_the_relative_folder() {
    assert_eq!(chosen(None, None), PathBuf::from("replay"));
}

/// The hook is for one run. It decides where *this* run looks and nothing
/// else — a QA run must not be able to redefine the trader's folder.
#[test]
fn the_hook_wins_this_run_without_touching_the_stored_pick() {
    assert_eq!(
        resolve_with(
            Some("E:/qa"),
            Some("D:/tape"),
            Some(PathBuf::from("/docs/Quantick"))
        ),
        "E:/qa",
    );
}

/// An empty hook is not a hook. `QUANTICK_REPLAY_DIR=` used to resolve to
/// the working directory, which is how a download landed beside the
/// executable.
#[test]
fn an_empty_hook_falls_through_to_the_pick() {
    assert_eq!(
        resolve_with(
            Some("  "),
            Some("D:/tape"),
            Some(PathBuf::from("/docs/Quantick"))
        ),
        "D:/tape",
    );
}
