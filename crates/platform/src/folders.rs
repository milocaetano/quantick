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
mod tests {
    use super::*;

    /// Each lookup answers a path or `None` on whatever OS runs the tests,
    /// and a path it does answer is absolute — never a relative guess.
    #[test]
    fn each_lookup_answers_an_absolute_path_or_none() {
        for (name, found) in [("documents", documents_dir()), ("home", home_dir())] {
            if let Some(path) = found {
                assert!(path.is_absolute(), "{name} folder is absolute: {path:?}");
            }
        }
    }
}
