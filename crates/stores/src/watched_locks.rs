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
//! It is written as version 5, which older builds leave alone. An older list is
//! read into rows ([`by_row`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::StoreError;
use crate::indicator_state::SavedInput;
use crate::versioned_store::{self, Format};

/// In the durable home, beside the other stores.
pub const FILE: &str = "watched-locks.toml";
const STORE: &str = "Watched locks";
const FORMAT: Format = Format {
    current: 5,
    oldest: 1,
    migrate: by_row,
};
/// Beside [`FILE`] while a lock counts.
pub const COUNTING_FILE: &str = "watched-locks.counting";

/// One watched lock as it is kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedLock {
    /// The row's own name. One script may have several.
    pub id: String,
    /// The file name of its script.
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
    /// The one asset it is on; `None`, every asset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
}

impl SavedLock {
    /// Whether both ask the same. One of them may be from before names, which
    /// the text implies; a value set to the default asks what the default does.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        let Self {
            id,
            script,
            source,
            names: _,
            inputs,
            unset: _,
            counts,
            asset,
        } = self;
        (id, script, source, inputs, counts, asset)
            == (
                &other.id,
                &other.script,
                &other.source,
                &other.inputs,
                &other.counts,
                &other.asset,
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

/// One input of a row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentInput {
    /// The row's id.
    pub script: String,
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
    /// The list is from a build whose counting locks held the simulator alone.
    pub sim_only: bool,
}

#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    #[serde(default)]
    locks: Vec<SavedLock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    today: Option<CountsToday>,
    /// Kept by a build whose counting locks hold every account, which said so.
    #[serde(default)]
    every_account: bool,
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
            versioned_store::parse_versioned::<Document>(text, &FORMAT)
        });
        let kept = match opened.loaded() {
            Some(Document {
                locks,
                today,
                every_account,
                ..
            }) => Kept {
                locks,
                today,
                lost: false,
                sim_only: !every_account,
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
            version: FORMAT.current,
            locks: locks.to_vec(),
            today: today.cloned(),
            every_account: true,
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

/// Version 5: a lock is a row of one script on one asset or on every one. Each
/// asset's own values become a row, with the common values under them, and the
/// common values stay a row for every asset: so no order is asked less.
fn by_row(from: u32, raw: &mut toml::Table) -> Result<(), StoreError> {
    if from != 4 {
        return Ok(());
    }
    // The scripts that had values by asset, and their rows.
    let mut split = BTreeMap::<String, BTreeSet<String>>::new();
    if let Some(locks) = raw.get_mut("locks") {
        rows(locks, &mut split)?;
    }
    let Some(today) = raw.get_mut("today").and_then(toml::Value::as_table_mut) else {
        return Ok(());
    };
    if let Some(locks) = today.get_mut("locks") {
        rows(locks, &mut split)?;
    }
    // What an agent changed of one of those holds every row of it for the day:
    // which of them it loosened is not told by the old names.
    let field = |of: &toml::Value| {
        of.get("script")
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
    };
    let inputs = today.get("agent").and_then(toml::Value::as_array);
    let locks = today.get("agent_locks").and_then(toml::Value::as_array);
    let mut agents: BTreeSet<_> = (inputs.into_iter().flatten()).filter_map(field).collect();
    let named = locks.into_iter().flatten().filter_map(toml::Value::as_str);
    agents.extend(named.map(str::to_owned));
    let held: Vec<toml::Value> = (split.into_iter())
        .filter(|(script, _)| agents.contains(script))
        .flat_map(|(_, rows)| rows.into_iter().map(Into::into))
        .collect();
    if !held.is_empty() {
        let none = || toml::Value::Array(Vec::new());
        if let Some(locks) = today
            .entry("agent_locks")
            .or_insert_with(none)
            .as_array_mut()
        {
            locks.extend(held);
        }
    }
    Ok(())
}

/// The locks of one old list as rows, those of one asset first.
fn rows(
    locks: &mut toml::Value,
    split: &mut BTreeMap<String, BTreeSet<String>>,
) -> Result<(), StoreError> {
    let unread = || StoreError::Migration("a lock is not in the shape it was kept".to_owned());
    let mut out = Vec::new();
    for mut lock in std::mem::take(locks.as_array_mut().ok_or_else(unread)?) {
        let table = lock.as_table_mut().ok_or_else(unread)?;
        let script = (table.get("script").and_then(toml::Value::as_str))
            .ok_or_else(unread)?
            .to_owned();
        table.insert("id".to_owned(), script.clone().into());
        if let Some(assets) = table.remove("assets") {
            for (asset, own) in assets.as_table().ok_or_else(unread)? {
                let mut row = table.clone();
                let id = format!("{script}@{asset}");
                for (name, value) in own.as_table().ok_or_else(unread)? {
                    set(&mut row, name, value).ok_or_else(unread)?;
                }
                let of = split.entry(script.clone()).or_default();
                of.extend([script.clone(), id.clone()]);
                row.insert("id".to_owned(), id.into());
                row.insert("asset".to_owned(), asset.clone().into());
                out.push(row.into());
            }
        }
        out.push(lock);
    }
    *locks = out.into();
    Ok(())
}

/// Give the input `name` of `row` this `value`, set and not by default.
fn set(row: &mut toml::Table, name: &str, value: &toml::Value) -> Option<()> {
    let empty = || toml::Value::Array(Vec::new());
    let names = row.entry("names").or_insert_with(empty).as_array_mut()?;
    let at = names.iter().position(|of| of.as_str() == Some(name));
    let at = at.unwrap_or_else(|| {
        names.push(name.into());
        names.len() - 1
    });
    let inputs = row.entry("inputs").or_insert_with(empty).as_array_mut()?;
    match inputs.get_mut(at) {
        Some(input) => input.clone_from(value),
        None => inputs.push(value.clone()),
    }
    if let Some(unset) = row.get_mut("unset").and_then(toml::Value::as_array_mut) {
        unset.retain(|of| of.as_str() != Some(name));
    }
    Some(())
}

#[cfg(test)]
#[path = "watched_locks_tests.rs"]
mod tests;
