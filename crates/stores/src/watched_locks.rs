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
//! With a value of one asset, or an input an agent loosened that waits, it is
//! version 3 for the same reason; with a lock an agent changed as a whole, or the
//! end of the day what an agent changed waits for, version 4.

use std::collections::BTreeMap;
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
/// The version of one in which a lock counts and no asset has its own values.
const COUNTED: u32 = 2;
/// The version of one in which nothing of an agent's waits for the end of a day.
const BY_ASSET: u32 = 3;
const FORMAT: Format = Format {
    current: 4,
    oldest: WATCHED_ONLY,
    // What an older one cannot hold is not there, and nothing else differs.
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
    /// The name of each value of `inputs`; empty in a list from before names,
    /// where they stand in the order `source` declares them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    /// One value per input it declares, in order.
    #[serde(default)]
    pub inputs: Vec<SavedInput>,
    /// The names of the inputs nobody set, which go by the default of whichever
    /// text it has; without `names` it is not known which.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unset: Vec<String>,
    /// It is asked before each order it judges, not after it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub counts: bool,
    /// The values an asset has of its own, by asset and input name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assets: BTreeMap<String, BTreeMap<String, SavedInput>>,
}

impl SavedLock {
    /// Whether both ask the same. One of them may be from before names, which
    /// the text implies; a value set to the default asks what the default does.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        let Self {
            script,
            source,
            names: _,
            inputs,
            unset: _,
            counts,
            assets,
        } = self;
        (script, source, inputs, counts, assets)
            == (
                &other.script,
                &other.source,
                &other.inputs,
                &other.counts,
                &other.assets,
            )
    }
}

/// The locks that count on one session date, while they are not the ones of the
/// list, which wait for the next, or the time zone moved on that date.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CountsToday {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The change that waits is an agent's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_agent: bool,
    /// The inputs an agent set last on that date: they are looser no earlier.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agent: Vec<AgentInput>,
    /// The locks an agent stopped, had count or gave another text on that date:
    /// none of it makes them looser earlier.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agent_locks: Vec<String>,
    /// When what an agent did or does on that date may count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_until: Option<DayEnd>,
    #[serde(default)]
    pub locks: Vec<SavedLock>,
}

/// The end of one session date, which no later change of the time zone brings
/// nearer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayEnd {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// Its midnight, in UTC milliseconds.
    pub ms: i64,
}

impl CountsToday {
    fn ends(&self) -> bool {
        self.agent_until.is_some() || !self.agent_locks.is_empty()
    }
}

/// One input of a lock in the list, for one asset or in common.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentInput {
    pub script: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    pub name: String,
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
            // Tried first as each is still written: no migration.
            (versioned_store::parse_versioned(text, &Format::only(WATCHED_ONLY)))
                .or_else(|_| versioned_store::parse_versioned(text, &Format::only(COUNTED)))
                .or_else(|_| versioned_store::parse_versioned(text, &Format::only(BY_ASSET)))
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
        let waiting = today.iter().flat_map(|today| &today.locks);
        let mut all = locks.iter().chain(waiting);
        let version = match counts {
            _ if today.is_some_and(CountsToday::ends) => FORMAT.current,
            _ if today.is_some_and(|today| !today.agent.is_empty()) => BY_ASSET,
            _ if all.any(|lock| !lock.assets.is_empty()) => BY_ASSET,
            true => COUNTED,
            false => WATCHED_ONLY,
        };
        let document = Document {
            version,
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
