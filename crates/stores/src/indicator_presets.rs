//! Named input setups the trader saves per indicator and picks again.
//!
//! A preset names the whole input set of one indicator *kind*. A versioned
//! TOML (override with `QUANTICK_INDICATOR_PRESETS`), read once at startup,
//! written on every change via temp file and rename; anything unreadable is
//! set aside and ignored. Values persist as [`SavedInput`]s in declaration order; "Default"
//! is not stored, it is the script's declared defaults.

use crate::StoreError;
use crate::error::report_unsaved;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::indicator_state::{SavedInput, SavedKind};
use crate::versioned_store;

/// In the durable cockpit home.
pub const PRESETS_FILE: &str = "indicator-presets.toml";
/// Bumped on breaking layout changes; unknown versions are ignored.
const FORMAT_VERSION: u32 = 1;
pub(crate) const FORMAT: versioned_store::Format = versioned_store::Format::only(FORMAT_VERSION);
pub const MAX_PRESETS_PER_KIND: usize = 24;
/// In bytes.
pub const MAX_NAME_LEN: usize = 40;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PresetEntry {
    kind: SavedKind,
    name: String,
    inputs: Vec<SavedInput>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PresetsFile {
    version: u32,
    #[serde(default)]
    presets: Vec<PresetEntry>,
}

#[derive(Debug, Default)]
pub struct PresetStore {
    /// Sorted by (kind's TOML form, name) at load and on insert, so the
    /// picker's order is stable whatever wrote the file.
    presets: Vec<PresetEntry>,
}

impl PresetStore {
    /// Empty when the file is missing, unreadable or from an unknown version,
    /// which is set aside first (see [`crate::versioned_store`]).
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let parse = |text: &str| versioned_store::parse_versioned::<PresetsFile>(text, &FORMAT);
        let Some(file) = versioned_store::open(path, "Indicator presets", parse).loaded() else {
            return Self::default();
        };
        // A preset saved on a retired built-in belongs to its twin; one the
        // twin already has under that name wins.
        let (renamed, presets): (Vec<_>, Vec<_>) =
            (file.presets.into_iter()).partition(|entry| twin_kind(&entry.kind).is_some());
        let mut store = Self { presets };
        for entry in renamed {
            let kind = twin_kind(&entry.kind).unwrap_or(entry.kind);
            if store.get(&kind, &entry.name).is_none() {
                store.presets.push(PresetEntry { kind, ..entry });
            }
        }
        store.sort();
        store
    }

    /// Alphabetical.
    pub fn names_for<'a>(&'a self, kind: &'a SavedKind) -> impl Iterator<Item = &'a str> {
        self.presets
            .iter()
            .filter(move |entry| entry.kind == *kind)
            .map(|entry| entry.name.as_str())
    }

    #[must_use]
    pub fn get(&self, kind: &SavedKind, name: &str) -> Option<&[SavedInput]> {
        self.presets
            .iter()
            .find(|entry| entry.kind == *kind && entry.name == name)
            .map(|entry| entry.inputs.as_slice())
    }

    #[must_use]
    pub fn is_full(&self, kind: &SavedKind) -> bool {
        self.names_for(kind).count() >= MAX_PRESETS_PER_KIND
    }

    /// Save `inputs` for `kind` under `name`, replacing one of that name.
    /// Refuses (false) a blank or too-long name, or a new name when full: never evicts.
    pub fn insert(&mut self, kind: &SavedKind, name: &str, inputs: Vec<SavedInput>) -> bool {
        let name = name.trim();
        if name.is_empty() || name.len() > MAX_NAME_LEN {
            return false;
        }
        if let Some(existing) = self
            .presets
            .iter_mut()
            .find(|entry| entry.kind == *kind && entry.name == name)
        {
            existing.inputs = inputs;
            return true;
        }
        if self.is_full(kind) {
            return false;
        }
        self.presets.push(PresetEntry {
            kind: kind.clone(),
            name: name.to_owned(),
            inputs,
        });
        self.sort();
        true
    }

    pub fn remove(&mut self, kind: &SavedKind, name: &str) -> bool {
        let before = self.presets.len();
        self.presets
            .retain(|entry| !(entry.kind == *kind && entry.name == name));
        self.presets.len() != before
    }

    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let file = PresetsFile {
            version: FORMAT_VERSION,
            presets: self.presets.clone(),
        };
        let written = toml::to_string_pretty(&file)
            .map_err(StoreError::parse)
            .and_then(|text| crate::atomic_write::atomic_write(path, text).map_err(StoreError::Io));
        report_unsaved(
            written,
            path,
            "INDICATOR_PRESETS_WRITE_FAILED",
            "presets_not_saved",
        )
    }

    /// By kind's TOML form (`SavedKind` has no `Ord`), then name.
    fn sort(&mut self) {
        self.presets.sort_by(|a, b| {
            let ka = toml::to_string(&a.kind).unwrap_or_default();
            let kb = toml::to_string(&b.kind).unwrap_or_default();
            ka.cmp(&kb).then_with(|| a.name.cmp(&b.name))
        });
    }
}

/// The bundle section gate: why `text` is not an indicator-presets file.
pub fn validate(text: &str) -> Result<(), StoreError> {
    versioned_store::validate::<PresetsFile>(text, &FORMAT, "indicator-presets")
}

/// The kind a preset saved on a retired built-in now belongs to.
fn twin_kind(kind: &SavedKind) -> Option<SavedKind> {
    let SavedKind::Script { name } = kind else {
        return None;
    };
    let twin = crate::script_library::twin_name(name);
    (twin != name).then(|| SavedKind::Script {
        name: twin.to_owned(),
    })
}

#[cfg(test)]
#[path = "indicator_presets_tests.rs"]
mod indicator_presets_tests;
