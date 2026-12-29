//! Named input setups the trader saves per indicator and picks again.
//!
//! A preset names the whole input set of one indicator *kind*; each kind has
//! its own list, all in one file (override with
//! `QUANTICK_INDICATOR_PRESETS`). Values persist as [`SavedInput`]s in
//! declaration order; "Default" is not stored, it is the script's declared
//! defaults.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::StoreError;
use crate::indicator_state::{SavedInput, SavedKind};
use crate::preset_store::{PresetFile, Presets};

/// In the durable cockpit home.
pub const PRESETS_FILE: &str = "indicator-presets.toml";
const FILE: PresetFile = PresetFile {
    label: "Indicator presets",
    section: "indicator-presets",
    write_failed: "INDICATOR_PRESETS_WRITE_FAILED",
};

#[derive(Debug, Serialize, Deserialize)]
struct PresetEntry {
    kind: SavedKind,
    name: String,
    inputs: Vec<SavedInput>,
}

/// One list per indicator kind.
pub type PresetStore = Presets<Vec<SavedInput>, SavedKind>;

impl PresetStore {
    #[must_use]
    pub fn load(path: &Path) -> Self {
        // A preset saved on a retired built-in belongs to its twin; one the
        // twin already has under that name wins.
        let (renamed, own): (Vec<_>, Vec<_>) = FILE
            .load::<Vec<PresetEntry>>(path)
            .into_iter()
            .partition(|entry| twin_kind(&entry.kind).is_some());
        let mut store = Self::default();
        for entry in own {
            store.keep(entry.kind, entry.name, entry.inputs);
        }
        for entry in renamed {
            let kind = twin_kind(&entry.kind).unwrap_or(entry.kind);
            if store.get(&kind, &entry.name).is_none() {
                store.keep(kind, entry.name, entry.inputs);
            }
        }
        store
    }

    #[must_use]
    pub fn get(&self, kind: &SavedKind, name: &str) -> Option<&[SavedInput]> {
        self.get_in(kind, name).map(Vec::as_slice)
    }

    /// Refuses (false) a blank or over-long name, or a new one when `kind` is full.
    pub fn insert(&mut self, kind: &SavedKind, name: &str, inputs: Vec<SavedInput>) -> bool {
        self.insert_in(kind, name, inputs)
    }

    pub fn remove(&mut self, kind: &SavedKind, name: &str) -> bool {
        self.remove_in(kind, name)
    }

    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let entries: Vec<_> = self
            .rows()
            .map(|(kind, name, inputs)| PresetEntry {
                kind: kind.clone(),
                name: name.to_owned(),
                inputs: inputs.clone(),
            })
            .collect();
        FILE.save(path, entries)
    }
}

/// The bundle section gate: why `text` is not an indicator-presets file.
pub fn validate(text: &str) -> Result<(), StoreError> {
    FILE.validate::<Vec<PresetEntry>>(text)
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
