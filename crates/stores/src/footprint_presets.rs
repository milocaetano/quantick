//! Named tape-reading setups (footprint configs) the trader saves and picks again.
//!
//! One [`Presets`] list (`QUANTICK_FOOTPRINT_PRESETS` overrides the file).
//! Presets store appearance and thresholds only: picking one never switches
//! the layer on, changes which pane draws what, or reaches the tape.

use std::collections::BTreeMap;
use std::path::Path;

use crate::StoreError;
use crate::footprint_config::{self, FootprintConfig, FootprintFile};
pub use crate::preset_store::{MAX_NAME_LEN, MAX_PRESETS};
use crate::preset_store::{PresetFile, Presets};

/// The file's name inside the durable cockpit home; see `crate::home`.
pub const PRESETS_FILE: &str = "footprint-presets.toml";
const FILE: PresetFile = PresetFile {
    label: "Footprint presets",
    section: "footprint-presets",
    write_failed: "FOOTPRINT_PRESETS_WRITE_FAILED",
};

/// By name.
type Saved = BTreeMap<String, FootprintFile>;

/// The named setups this run knows about.
pub type PresetStore = Presets<FootprintConfig>;

impl PresetStore {
    /// The file's first [`MAX_PRESETS`], each validated as a hand-written
    /// config is: a meaning-breaking knob degrades to its default.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let mut store = Self::default();
        for (name, data) in FILE.load::<Saved>(path).into_iter().take(MAX_PRESETS) {
            store.keep((), name, footprint_config::resolve(data));
        }
        store
    }

    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let saved: Saved = self
            .rows()
            .map(|(_, name, config)| (name.to_owned(), footprint_config::to_file(config)))
            .collect();
        FILE.save(path, saved)
    }
}

/// The bundle section gate: why `text` is not a footprint-presets file.
pub fn validate(text: &str) -> Result<(), StoreError> {
    FILE.validate::<Saved>(text)
}

#[cfg(test)]
#[path = "footprint_presets_tests.rs"]
mod footprint_presets_tests;
