//! `watched-locks.toml`: the lock scripts watched or counting, kept across
//! launches.
//!
//! Each holds the whole text it had when it was enabled, so what is asked
//! after a restart is what was asked before it, whatever became of the file.
//! Never in the trading lock's own rules file. A file this build cannot use is
//! dealt with as every store's is ([`crate::versioned_store`]): a newer one stays
//! as it is and every change is refused for the session, saying why.
//!
//! While a lock counts, an empty file stands beside the list ([`COUNTING_FILE`]).
//! A list that is gone or cannot be used beside it held one: [`Kept::lost`].
//!
//! It is written as version 1, which older builds read, until a lock counts:
//! then as version 2, which they leave alone, as they would drop what counts.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::StoreError;
use crate::indicator_state::SavedInput;
use crate::versioned_store::{self, Format};

/// In the durable home, beside the other stores.
pub const FILE: &str = "watched-locks.toml";
const STORE: &str = "Watched locks";
/// The version of a list in which nothing counts.
const WATCHED_ONLY: u32 = 1;
const FORMAT: Format = Format {
    current: 2,
    oldest: WATCHED_ONLY,
    // Nothing counts there, and nothing else differs.
    migrate: |_, _| Ok(()),
};
/// Beside [`FILE`] while a lock counts.
pub const COUNTING_FILE: &str = "watched-locks.counting";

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
    /// It is asked before each order it judges, not after it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub counts: bool,
}

/// The locks that count on one session date, while they are not the ones of the
/// list: those wait for the next.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CountsToday {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The change that waits is an agent's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_agent: bool,
    #[serde(default)]
    pub locks: Vec<SavedLock>,
}

/// What [`WatchedLocksFile`] keeps.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Kept {
    /// In the order they were enabled.
    pub locks: Vec<SavedLock>,
    pub today: Option<CountsToday>,
    /// A lock counted, and the list that named it is gone or cannot be used.
    pub lost: bool,
}

#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    #[serde(default)]
    locks: Vec<SavedLock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    today: Option<CountsToday>,
}

/// The file the watched locks are kept in.
#[derive(Debug)]
pub struct WatchedLocksFile {
    path: PathBuf,
}

impl WatchedLocksFile {
    /// Open `path`: the file, and what it holds; nothing when it is missing or
    /// cannot be used ([`Self::problem`]).
    #[must_use]
    pub fn open(path: &Path) -> (Self, Kept) {
        let opened = versioned_store::open(path, STORE, |text| {
            // Tried first as it is written while nothing counts: no migration.
            (versioned_store::parse_versioned(text, &Format::only(WATCHED_ONLY)))
                .or_else(|_| versioned_store::parse_versioned::<Document>(text, &FORMAT))
        });
        let kept = match opened.loaded() {
            Some(Document { locks, today, .. }) => Kept {
                locks,
                today,
                lost: false,
            },
            None => Kept {
                lost: path.with_file_name(COUNTING_FILE).exists(),
                ..Kept::default()
            },
        };
        let path = path.to_path_buf();
        (Self { path }, kept)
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

    /// Keep `locks`, and `today` while other locks count, and nothing else.
    ///
    /// # Errors
    ///
    /// [`Self::refusal`], or the disk refused the write; what was kept before
    /// stands.
    pub fn save(&self, locks: &[SavedLock], today: Option<&CountsToday>) -> Result<(), StoreError> {
        if let Some(refusal) = self.refusal() {
            return Err(refusal);
        }
        let counts = today.is_some() || locks.iter().any(|lock| lock.counts);
        let document = Document {
            version: if counts { FORMAT.current } else { WATCHED_ONLY },
            locks: locks.to_vec(),
            today: today.cloned(),
        };
        let text = toml::to_string_pretty(&document).map_err(StoreError::parse)?;
        let marker = self.path.with_file_name(COUNTING_FILE);
        let not_saved = |error| StoreError::io("the watched locks could not be saved", error);
        // First there and last gone, so a list is never without it.
        if counts && !marker.exists() {
            crate::atomic_write::atomic_write(&marker, "").map_err(not_saved)?;
        }
        crate::atomic_write::atomic_write(&self.path, text).map_err(not_saved)?;
        if !counts {
            // One left there only matters should the list be lost.
            let _ = std::fs::remove_file(&marker);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "watched_locks_tests.rs"]
mod tests;
