//! The one list of named presets, and the one shape of a presets file.
//!
//! A kind of preset is a [`Presets`] of its value plus a `PresetFile`; its
//! module says only how a value is saved. The file is a versioned TOML, read
//! once at startup and written on every change; anything unreadable is set
//! aside and ignored entirely (see [`crate::versioned_store`]).

use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::StoreError;
use crate::error::report_unsaved;
use crate::versioned_store;

/// Most presets one list takes: a name list is a menu, not a database.
pub const MAX_PRESETS: usize = 24;
/// Longest a preset name may be, in characters, as the name fields count them.
pub const MAX_NAME_LEN: usize = 40;
/// Shared by every presets file; unknown versions are ignored.
pub(crate) const FORMAT: versioned_store::Format = versioned_store::Format::only(1);

/// `name` as a list keeps it, trimmed; `None` when blank or over-long.
pub(crate) fn clean_name(name: &str) -> Option<&str> {
    let name = name.trim();
    (!name.is_empty() && name.chars().count() <= MAX_NAME_LEN).then_some(name)
}

/// Named values in alphabetical order. `G` groups them when a kind keeps a
/// list per something; names and the cap then hold within a group.
#[derive(Debug, Clone, PartialEq)]
pub struct Presets<T, G = ()> {
    /// Sorted by name alone, whatever the group: the order the file is written
    /// in. A hand-edited file may repeat a name: the first answers.
    rows: Vec<(G, String, T)>,
}

impl<T, G> Default for Presets<T, G> {
    fn default() -> Self {
        Self { rows: Vec::new() }
    }
}

impl<T, G: Clone + PartialEq> Presets<T, G> {
    /// List a file's row as it is, after any of the same name: the name rules
    /// and the cap hold for new saves only.
    pub(crate) fn keep(&mut self, group: G, name: String, value: T) {
        let at = self.rows.partition_point(|(_, held, _)| *held <= name);
        self.rows.insert(at, (group, name, value));
    }

    pub(crate) fn rows(&self) -> impl Iterator<Item = (&G, &str, &T)> {
        self.rows
            .iter()
            .map(|(group, name, value)| (group, name.as_str(), value))
    }

    /// Alphabetical.
    pub fn names_for<'a>(&'a self, group: &'a G) -> impl Iterator<Item = &'a str> {
        self.rows()
            .filter(move |(held, _, _)| *held == group)
            .map(|(_, name, _)| name)
    }

    pub(crate) fn get_in(&self, group: &G, name: &str) -> Option<&T> {
        self.rows
            .iter()
            .find(|(held, own, _)| held == group && own == name)
            .map(|(_, _, value)| value)
    }

    pub(crate) fn insert_in(&mut self, group: &G, name: &str, value: T) -> bool {
        let Some(name) = clean_name(name) else {
            return false;
        };
        let held = self
            .rows
            .iter_mut()
            .find(|(held, own, _)| held == group && own == name);
        if let Some((_, _, held)) = held {
            *held = value;
            return true;
        }
        if self.names_for(group).count() >= MAX_PRESETS {
            return false;
        }
        self.keep(group.clone(), name.to_owned(), value);
        true
    }

    pub(crate) fn remove_in(&mut self, group: &G, name: &str) -> bool {
        let before = self.rows.len();
        self.rows
            .retain(|(held, own, _)| held != group || own != name);
        self.rows.len() != before
    }
}

/// The one ungrouped list most kinds keep.
impl<T> Presets<T> {
    /// Alphabetical.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names_for(&())
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&T> {
        self.get_in(&(), name)
    }

    /// Whether a new name would be refused.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.rows.len() >= MAX_PRESETS
    }

    /// Save `value` under `name`, replacing one of that name. Refuses (false)
    /// a blank or over-long name, or a new name when full: never evicts.
    pub fn insert(&mut self, name: &str, value: T) -> bool {
        self.insert_in(&(), name, value)
    }

    pub fn remove(&mut self, name: &str) -> bool {
        self.remove_in(&(), name)
    }
}

/// A presets file: `P` is how its kind saves the list.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Document<P> {
    pub(crate) version: u32,
    #[serde(default)]
    pub(crate) presets: P,
}

/// How one kind's file names itself to the trader, the bundle gate and the log.
pub(crate) struct PresetFile {
    pub(crate) label: &'static str,
    pub(crate) section: &'static str,
    pub(crate) write_failed: &'static str,
}

impl PresetFile {
    /// Empty when the file is missing, unreadable or from an unknown version,
    /// which is set aside first.
    pub(crate) fn load<P: Default + DeserializeOwned>(&self, path: &Path) -> P {
        let parse = |text: &str| versioned_store::parse_versioned::<Document<P>>(text, &FORMAT);
        versioned_store::open(path, self.label, parse)
            .loaded()
            .map(|file| file.presets)
            .unwrap_or_default()
    }

    /// Replace the file; a failure is logged and handed back.
    pub(crate) fn save<P: Serialize>(&self, path: &Path, presets: P) -> Result<(), StoreError> {
        let file = Document {
            version: FORMAT.current,
            presets,
        };
        let written = toml::to_string_pretty(&file)
            .map_err(StoreError::parse)
            .and_then(|text| crate::atomic_write::atomic_write(path, text).map_err(StoreError::Io));
        report_unsaved(written, path, self.write_failed, "presets_not_saved")
    }

    /// The bundle section gate: why `text` is not a file of this kind.
    pub(crate) fn validate<P: Default + DeserializeOwned>(
        &self,
        text: &str,
    ) -> Result<(), StoreError> {
        versioned_store::validate::<Document<P>>(text, &FORMAT, self.section)
    }
}

#[cfg(test)]
#[path = "preset_store_tests.rs"]
mod preset_store_tests;
