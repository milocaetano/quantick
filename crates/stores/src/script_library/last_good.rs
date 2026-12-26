//! The last source of each library file that ran without a fault over the
//! charts showing it, kept in [`FOLDER`] beside the scripts. A chart draws it
//! when the file itself no longer works. The script's own file is never
//! written here.

use super::persistence::{read_source, write_source};
use super::{ScriptLibrary, ScriptOrigin};
use crate::StoreError;
use std::path::PathBuf;

/// The folder inside the scripts folder; the library lists only files, so
/// nothing in it is ever a script to pick.
pub const FOLDER: &str = "last-good";

impl ScriptLibrary {
    /// Where the copy of entry `index` is; `None` for a built-in, which
    /// cannot break.
    fn last_good_path(&self, index: usize) -> Option<PathBuf> {
        let entry = self.entries.get(index)?;
        matches!(entry.origin, ScriptOrigin::File(_))
            .then(|| self.directory.join(FOLDER).join(&entry.name))
    }

    /// The last source of entry `index` that worked. A copy that cannot be
    /// read is the same as none, and says so in the log.
    #[must_use]
    pub fn last_good(&self, index: usize) -> Option<String> {
        let path = self.last_good_path(index)?;
        match read_source(&path) {
            Ok(source) => Some(source),
            Err(StoreError::IoContext { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                None
            }
            Err(error) => {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "INDICATOR_LAST_GOOD_UNREADABLE",
                    path = %path.display(),
                    error = %error,
                    action = "no_older_version_offered",
                    "cannot read the last good version of an indicator script"
                );
                None
            }
        }
    }

    /// Keep `source` as the last version of entry `index` that worked, unless
    /// it is kept already; whether it was written.
    ///
    /// # Errors
    ///
    /// The copy could not be written; the one kept before stays.
    pub fn keep_last_good(&self, index: usize, source: &str) -> Result<bool, StoreError> {
        let Some(path) = self.last_good_path(index) else {
            return Ok(false);
        };
        if read_source(&path).is_ok_and(|kept| kept == source) {
            return Ok(false);
        }
        std::fs::create_dir_all(self.directory.join(FOLDER))
            .map_err(|e| StoreError::io("cannot create the last good versions folder", e))?;
        let temporary = path.with_added_extension("saving");
        // Left by a write that was cut short: without this none could follow.
        let _ = std::fs::remove_file(&temporary);
        write_source(&temporary, source, true)?;
        let replaced = std::fs::rename(&temporary, &path)
            .map_err(|e| StoreError::io("cannot replace the last good version", e));
        if replaced.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        replaced.map(|()| true)
    }
}

#[cfg(test)]
#[path = "last_good_tests.rs"]
mod last_good_tests;
