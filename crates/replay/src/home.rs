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
#[path = "home_tests.rs"]
mod home_tests;
