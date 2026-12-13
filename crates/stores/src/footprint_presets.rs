//! Named tape-reading setups (footprint configs) the trader saves and picks again.
//!
//! A versioned TOML (`QUANTICK_FOOTPRINT_PRESETS` overrides), read once at startup,
//! written on every change via temp file + rename. Anything unreadable is set
//! aside and ignored entirely (see [`crate::versioned_store`]). Presets store appearance and thresholds only: picking one never
//! switches the layer on, changes which pane draws what, or reaches the tape.

use crate::StoreError;
use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::footprint_config::{self, FootprintConfig};
use crate::versioned_store;

/// The file's name inside the durable cockpit home; see `crate::home`.
pub const PRESETS_FILE: &str = "footprint-presets.toml";
/// Bumped on breaking layout changes; unknown versions are ignored.
const FORMAT_VERSION: u32 = 1;
pub(crate) const FORMAT: versioned_store::Format = versioned_store::Format::only(FORMAT_VERSION);
/// Most presets one store keeps: a name list is a menu, not a database.
pub const MAX_PRESETS: usize = 24;
/// Longest a preset name may be.
pub const MAX_NAME_LEN: usize = 40;

#[derive(Debug, Serialize, Deserialize)]
struct PresetsFile {
    version: u32,
    /// By name; `BTreeMap`, so the picker order is alphabetical whatever wrote it.
    #[serde(default)]
    presets: BTreeMap<String, footprint_config::FootprintFile>,
}

/// The named setups this run knows about.
#[derive(Debug, Default)]
pub struct PresetStore {
    presets: BTreeMap<String, FootprintConfig>,
}

impl PresetStore {
    /// Load from `path`; empty when the file is missing, unreadable or from
    /// an unknown version, which is set aside first.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let parse = |text: &str| versioned_store::parse_versioned::<PresetsFile>(text, &FORMAT);
        let Some(file) = versioned_store::open(path, "Footprint presets", parse).loaded() else {
            return Self::default();
        };
        Self {
            presets: file
                .presets
                .into_iter()
                .take(MAX_PRESETS)
                // Same validation as a hand-written file: a meaning-breaking knob
                // degrades to its default.
                .map(|(name, data)| (name, footprint_config::resolve(data)))
                .collect(),
        }
    }

    /// Every preset name, alphabetically.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.presets.keys().map(String::as_str)
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&FootprintConfig> {
        self.presets.get(name)
    }

    /// Whether another preset would fit.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.presets.len() >= MAX_PRESETS
    }

    /// Save `config` under `name`, replacing a preset of that name. Returns whether it
    /// landed: a blank or over-long name, or a full store, refuses (never evicts).
    pub fn insert(&mut self, name: &str, config: &FootprintConfig) -> bool {
        let name = name.trim();
        if name.is_empty() || name.len() > MAX_NAME_LEN {
            return false;
        }
        if self.is_full() && !self.presets.contains_key(name) {
            return false;
        }
        self.presets.insert(name.to_owned(), config.clone());
        true
    }

    pub fn remove(&mut self, name: &str) -> bool {
        self.presets.remove(name).is_some()
    }

    /// Write the store. See the [module docs](self).
    pub fn save(&self, path: &Path) {
        let file = PresetsFile {
            version: FORMAT_VERSION,
            presets: self
                .presets
                .iter()
                .map(|(name, config)| (name.clone(), footprint_config::to_file(config)))
                .collect(),
        };
        let Ok(text) = toml::to_string_pretty(&file) else {
            return;
        };
        if let Err(error) = crate::atomic_write::atomic_write(path, text) {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "FOOTPRINT_PRESETS_WRITE_FAILED",
                path = %path.display(),
                %error,
                action = "presets_not_saved",
                "could not save the footprint presets"
            );
        }
    }
}

/// Parse a footprint-presets file, reporting why it is not one (the bundle gate).
pub fn validate(text: &str) -> Result<(), StoreError> {
    versioned_store::validate::<PresetsFile>(text, &FORMAT, "footprint-presets")
}

#[cfg(test)]
#[path = "footprint_presets_tests.rs"]
mod footprint_presets_tests;
