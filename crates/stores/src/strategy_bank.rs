//! The strategy bank: the trader's named strategy presets, one versioned TOML
//! file of `name → preset`, written back after every change. An unreadable or
//! unknown-version file is set aside or kept (see [`crate::versioned_store`]).
//! The preset and its vintage-floor migration are `quantick_strategy::presets`'.

use crate::StoreError;
use crate::error::report_unsaved;
use std::collections::BTreeMap;
use std::path::PathBuf;

use quantick_strategy::presets::{StoredPreset, adopt_vintage_floors};
use serde::{Deserialize, Serialize};

use crate::versioned_store;

/// In the durable cockpit home.
pub const STRATEGIES_FILE: &str = "quantick-strategies.toml";
const FORMAT: versioned_store::Format = versioned_store::Format::only(1);

#[derive(Debug, Serialize, Deserialize)]
struct StoreFile {
    version: u32,
    #[serde(default)]
    presets: BTreeMap<String, StoredPreset>,
}

/// The in-memory bank (bank edits are rare, event-driven work, never on the
/// frame path).
#[derive(Debug)]
pub struct StrategyBank {
    path: PathBuf,
    presets: BTreeMap<String, StoredPreset>,
}

impl StrategyBank {
    /// Empty when the file is missing, unreadable or from an unknown version.
    #[must_use]
    pub fn load_from(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let parse = |text: &str| versioned_store::parse_versioned::<StoreFile>(text, &FORMAT);
        let mut presets = versioned_store::open(&path, "Strategy presets", parse)
            .loaded()
            .map(|file| file.presets)
            .unwrap_or_default();
        adopt_vintage_floors(&mut presets);
        Self { path, presets }
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.presets.keys().map(String::as_str)
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&StoredPreset> {
        self.presets.get(name)
    }

    /// Every preset with its name, in name order: what a picker lists.
    #[must_use]
    pub fn rows(&self) -> Vec<(String, StoredPreset)> {
        self.presets.clone().into_iter().collect()
    }

    /// Save (or overwrite) a named preset and write the file back.
    pub fn save(&mut self, name: &str, preset: StoredPreset) -> Result<(), StoreError> {
        self.presets.insert(name.trim().to_owned(), preset);
        self.write_back()
    }

    pub fn remove(&mut self, name: &str) -> Result<(), StoreError> {
        match self.presets.remove(name) {
            Some(_) => self.write_back(),
            None => Ok(()),
        }
    }

    fn write_back(&self) -> Result<(), StoreError> {
        let file = StoreFile {
            version: FORMAT.current,
            presets: self.presets.clone(),
        };
        let written = toml::to_string_pretty(&file)
            .map_err(StoreError::parse)
            .and_then(|text| {
                crate::atomic_write::atomic_write(&self.path, text).map_err(StoreError::Io)
            });
        report_unsaved(
            written,
            &self.path,
            "STRATEGY_BANK_WRITE_FAILED",
            "bank_not_saved",
        )
    }
}

#[cfg(test)]
#[path = "strategy_bank_tests.rs"]
mod strategy_bank_tests;
