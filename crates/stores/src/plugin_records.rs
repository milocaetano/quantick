//! `plugin-<id>.toml`: the texts quantick keeps for one built-in plugin
//! ([`quantick_plugin_api::storage`]), in the durable home beside the other
//! stores.
//!
//! The file is read for each call and nothing is held between two. One that this
//! build cannot use is dealt with as every store's is
//! ([`crate::versioned_store`]), and said for the session ([`PluginRecords::problem`]);
//! one the disk does not let be read stays where it is. No workspace bundle
//! carries them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use quantick_plugin_api::storage::{KEY_CHARS, RECORDS, Storage, TEXT_CHARS};
use serde::{Deserialize, Serialize};

use crate::StoreError;
use crate::versioned_store::{self, Format};

const FORMAT: Format = Format::only(1);

/// The file of the plugin `id`.
#[must_use]
pub fn file_name(id: &str) -> String {
    format!("plugin-{id}.toml")
}

/// Strict, so a file that lost its `records` line is damaged, not empty.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    records: BTreeMap<String, String>,
}

/// One plugin's texts as its file holds them. A change is on the disk when its
/// call answers `Ok`; after an error the file is as it was.
pub struct PluginRecords {
    path: PathBuf,
    storage: Storage,
    kept: BTreeMap<String, String>,
}

impl PluginRecords {
    /// Open `path` for the plugin the trader knows as `name`.
    ///
    /// # Errors
    ///
    /// The file is there and the disk does not let it be read now.
    pub fn open(path: &Path, name: &str, storage: Storage) -> Result<Self, StoreError> {
        use std::io::ErrorKind::{InvalidData, NotFound};
        // A busy file is not a damaged one: it is not set aside for that.
        if let Err(error) = std::fs::read_to_string(path)
            && !matches!(error.kind(), NotFound | InvalidData)
        {
            return Err(StoreError::io(format!("{name} could not be read"), error));
        }
        let opened = versioned_store::open(path, name, |text| {
            versioned_store::parse_versioned::<Document>(text, &FORMAT)
        });
        Ok(Self {
            path: path.to_path_buf(),
            storage,
            kept: opened.loaded().map(|kept| kept.records).unwrap_or_default(),
        })
    }

    /// The texts by key.
    #[must_use]
    pub fn kept(&self) -> &BTreeMap<String, String> {
        &self.kept
    }

    /// Why the file there was not used this session, when it was not.
    #[must_use]
    pub fn problem(&self) -> Option<String> {
        versioned_store::notice(&self.path)
    }

    /// Keep a new text.
    ///
    /// # Errors
    ///
    /// `key` has one already, there is no room, the plugin or a limit refuses
    /// them, or the disk did.
    pub fn write(&mut self, key: &str, text: &str) -> Result<(), StoreError> {
        let one = self.storage.one;
        if self.kept.contains_key(key) {
            return Err(StoreError::invalid(format!(
                "there is a {one} under `{key}` already; change it or delete it first"
            )));
        }
        if self.kept.len() >= RECORDS {
            return Err(StoreError::invalid(format!(
                "{RECORDS} are kept already, the most there may be; delete a {one} first"
            )));
        }
        self.put(key, text)
    }

    /// Put `text` in the place of the one under `key`, which is answered.
    ///
    /// # Errors
    ///
    /// `key` has none, the plugin or a limit refuses the text, or the disk did.
    pub fn change(&mut self, key: &str, text: &str) -> Result<String, StoreError> {
        let was = self.at(key)?;
        self.put(key, text)?;
        Ok(was)
    }

    /// Delete the one under `key`, which is answered.
    ///
    /// # Errors
    ///
    /// `key` has none, or the disk refused.
    pub fn delete(&mut self, key: &str) -> Result<String, StoreError> {
        let was = self.at(key)?;
        self.kept.remove(key);
        self.save()?;
        Ok(was)
    }

    fn at(&self, key: &str) -> Result<String, StoreError> {
        self.kept.get(key).cloned().ok_or_else(|| {
            let why = self
                .problem()
                .map_or_else(String::new, |why| format!("; {why}"));
            StoreError::not_found(format!(
                "there is no {} under `{key}`{why}",
                self.storage.one
            ))
        })
    }

    fn put(&mut self, key: &str, text: &str) -> Result<(), StoreError> {
        let most_text = self.storage.chars.min(TEXT_CHARS);
        for (name, what, most) in [("key", key, KEY_CHARS), ("text", text, most_text)] {
            let long = what.chars().count();
            if long > most {
                return Err(StoreError::invalid(format!(
                    "the {name} has {long} characters, and at most {most} fit"
                )));
            }
        }
        if key.is_empty() || key.trim() != key || key.chars().any(char::is_control) {
            return Err(StoreError::invalid(
                "the key is one line, without spaces around it",
            ));
        }
        if let Some(why) = (self.storage.refuses)(key, text) {
            return Err(StoreError::invalid(why));
        }
        self.kept.insert(key.to_owned(), text.to_owned());
        self.save()
    }

    fn save(&self) -> Result<(), StoreError> {
        quantick_workspace::write_refusal::guard_write(&self.path)?;
        if versioned_store::refused(&self.path) {
            return Err(StoreError::Refused(self.problem().unwrap_or_default()));
        }
        let document = Document {
            version: FORMAT.current,
            records: self.kept.clone(),
        };
        let text = toml::to_string_pretty(&document).map_err(StoreError::parse)?;
        crate::atomic_write::atomic_write(&self.path, text)
            .map_err(|error| StoreError::io("nothing changed: the file could not be saved", error))
    }
}

#[cfg(test)]
#[path = "plugin_records_tests.rs"]
mod tests;
