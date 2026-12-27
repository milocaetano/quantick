//! `watched-locks.toml`: the lock scripts being watched, kept across launches.
//!
//! Each holds the whole text it had when it was enabled, so what is asked
//! after a restart is what was asked before it, whatever became of the file.
//! Never in the trading lock's own rules file: watching changes no order. A
//! file this build cannot use is dealt with as every store's is
//! ([`crate::versioned_store`]): a newer one stays as it is and every change
//! is refused for the session, saying why.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::StoreError;
use crate::indicator_state::SavedInput;
use crate::versioned_store::{self, Format};

/// In the durable home, beside the other stores.
pub const FILE: &str = "watched-locks.toml";
const STORE: &str = "Watched locks";
const FORMAT: Format = Format::only(1);

/// One watched lock as it is kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedLock {
    /// The file name it is known by.
    pub script: String,
    /// The text it was enabled with.
    pub source: String,
    /// One value per input it declares, in order.
    #[serde(default)]
    pub inputs: Vec<SavedInput>,
}

#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    #[serde(default)]
    locks: Vec<SavedLock>,
}

/// The file the watched locks are kept in.
#[derive(Debug)]
pub struct WatchedLocksFile {
    path: PathBuf,
}

impl WatchedLocksFile {
    /// Open `path`: the file, and the locks it holds in the order they were
    /// enabled; none when it is missing or cannot be used ([`Self::problem`]).
    #[must_use]
    pub fn open(path: &Path) -> (Self, Vec<SavedLock>) {
        let opened = versioned_store::open(path, STORE, |text| {
            versioned_store::parse_versioned::<Document>(text, &FORMAT)
        });
        let locks = opened.loaded().map_or_else(Vec::new, |saved| saved.locks);
        let path = path.to_path_buf();
        (Self { path }, locks)
    }

    /// Why the file there was not used, when it was not.
    #[must_use]
    pub fn problem(&self) -> Option<String> {
        versioned_store::notice(&self.path)
    }

    /// Why no change can be kept this session, when none can: the file there
    /// must stay as it is, or the session writes no store.
    #[must_use]
    pub fn refusal(&self) -> Option<StoreError> {
        let session = quantick_workspace::write_refusal::writes_refused();
        (session.map(|refused| refused.to_string()))
            .or_else(|| (self.problem()).filter(|_| versioned_store::refused(&self.path)))
            .map(StoreError::Refused)
    }

    /// Keep `locks` and nothing else.
    ///
    /// # Errors
    ///
    /// [`Self::refusal`], or the disk refused the write; what was kept before
    /// stands.
    pub fn save(&self, locks: &[SavedLock]) -> Result<(), StoreError> {
        if let Some(refusal) = self.refusal() {
            return Err(refusal);
        }
        let document = Document {
            version: FORMAT.current,
            locks: locks.to_vec(),
        };
        let text = toml::to_string_pretty(&document).map_err(StoreError::parse)?;
        crate::atomic_write::atomic_write(&self.path, text)
            .map_err(|error| StoreError::io("the watched locks could not be saved", error))
    }
}

#[cfg(test)]
#[path = "watched_locks_tests.rs"]
mod tests;
