//! Where recorded sessions live by default, and how that choice survives a restart.
//!
//! Order: `QUANTICK_REPLAY_DIR` (one run) > the folder picked in-app (the workspace file) >
//! `Documents/Quantick/replay`. The home is never created here: a missing folder scans to
//! "no sessions" and the first download makes it.
//!
//! A session day of B3 tape is ~60 MB, so when the documents folder is inside OneDrive the tape
//! lands under the user's home folder instead, which does not sync (see `tape_shelf`).

use std::path::PathBuf;

/// The environment variable OneDrive sets to its own root on Windows, present only when the sync
/// client is set up for this account; the folder's name is not evidence of anything.
pub const SYNCED_ROOT_ENV: &str = "OneDrive";

const REPLAY_DIR: &str = "replay";

/// The default home given a shelf, or a cwd-relative `replay` when the platform reports no folder
/// to hang one off (headless CI, bare setups).
#[must_use]
pub fn default_dir(shelf: Option<PathBuf>) -> PathBuf {
    shelf.map_or_else(|| PathBuf::from(REPLAY_DIR), |shelf| shelf.join(REPLAY_DIR))
}

/// The shelf recordings hang off: the documents one, unless it sits inside a synced folder; then
/// the user's home folder. With no home folder reported, documents still wins.
#[must_use]
pub fn tape_shelf(
    shelf_name: &str,
    documents: Option<PathBuf>,
    synced_root: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    let documents = documents?;
    let synced = synced_root.is_some_and(|root| documents.starts_with(root));
    let base = if synced {
        home.or(Some(documents))
    } else {
        Some(documents)
    };
    base.map(|base| base.join(shelf_name))
}

/// The trader's stored pick when there is one, else the documents home. A blank stored pick is
/// no pick: honouring it would resolve to the process's working directory.
fn chosen(stored: Option<&str>, shelf: Option<PathBuf>) -> PathBuf {
    stored
        .map(str::trim)
        .filter(|stored| !stored.is_empty())
        .map_or_else(|| default_dir(shelf), PathBuf::from)
}

/// The replay folder for this run, given every input; the environment is passed in so the
/// answer does not depend on the machine the suite runs on.
#[must_use]
pub fn resolve_with(
    from_env: Option<&str>,
    stored: Option<&str>,
    shelf: Option<PathBuf>,
) -> String {
    let path = from_env
        .map(str::trim)
        .filter(|from_env| !from_env.is_empty())
        .map_or_else(|| chosen(stored, shelf), PathBuf::from);
    path.display().to_string()
}

#[cfg(test)]
mod tests {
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
}
