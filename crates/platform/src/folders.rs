//! The user's well-known folders: Known Folders on Windows, XDG on Linux.
//!
//! Path lookup only. When the platform reports no such folder the answer is
//! `None`; no path is ever invented here.

use std::path::PathBuf;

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

#[cfg(test)]
#[path = "folders_tests.rs"]
mod folders_tests;
