//! The user's well-known folders: Known Folders on Windows, XDG on Linux,
//! and showing a folder in the platform's file manager.
//!
//! When the platform reports no such folder the answer is `None`; no path is
//! ever invented here.

use std::path::{Path, PathBuf};

/// The user's documents folder, when the platform knows one.
#[must_use]
pub fn documents_dir() -> Option<PathBuf> {
    dirs::document_dir()
}

/// The user's home folder, when the platform knows one.
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

/// Open `path` in the platform's file manager, created first so the reveal
/// never points at nothing on a fresh install. A launcher that fails is
/// logged, never raised: a reveal is a courtesy.
pub fn reveal(path: &Path) {
    let _ = std::fs::create_dir_all(path);
    let launcher = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(error) = std::process::Command::new(launcher).arg(path).spawn() {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "FOLDER_REVEAL_FAILED",
            path = %path.display(),
            %error,
            "could not open a folder in the file manager"
        );
    }
}

#[cfg(test)]
#[path = "folders_tests.rs"]
mod folders_tests;
