//! Named chart appearances the trader saves and picks again, beside the
//! built-in candle presets.
//!
//! A versioned TOML (override with `QUANTICK_CANDLE_PRESETS`), read once at
//! startup and written on every change through
//! `crate::atomic_write::atomic_write`; an unusable file is set aside whole
//! ([`crate::versioned_store`]) and ignored. File
//! entries pass the same gate a new save does; refused ones are set aside
//! ([`CandlePresetStore::set_aside`]) and written back as read. A change that
//! cannot be written is undone. A built-in preset changes the candles only; a
//! saved one is the whole look (candles and canvas), and may not shadow a
//! built-in name. The document mirrors the style so the chart crate stays
//! free of serde.

use crate::StoreError;
use std::collections::BTreeMap;
use std::path::Path;

use crate::chart_style::StyleFile;
use crate::versioned_store;
use quantick_chart::style::{CandlePreset, ChartStyle};
use serde::{Deserialize, Serialize};

/// In the durable cockpit home.
pub const PRESETS_FILE: &str = "candle-presets.toml";
/// Bumped on breaking layout changes; unknown versions are ignored.
const FORMAT_VERSION: u32 = 1;
pub(crate) const FORMAT: versioned_store::Format = versioned_store::Format::only(FORMAT_VERSION);
pub const MAX_PRESETS: usize = 24;
/// In characters.
pub const MAX_NAME_LEN: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveRefusal {
    /// Blank, or longer than [`MAX_NAME_LEN`].
    BadName,
    BuiltInName,
    /// [`MAX_PRESETS`] already, and the name is new: nothing is evicted.
    Full,
}

impl SaveRefusal {
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::BadName => "a preset name must be 1 to 40 characters",
            Self::BuiltInName => "that name belongs to a built-in preset",
            Self::Full => "the preset list is full; delete one first",
        }
    }
}

/// Why a preset change did not land. Either way, nothing changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetError {
    Refused(&'static str),
    /// The change could not be written to disk, so it was undone.
    NotWritten(String),
}

impl PresetError {
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Refused(reason) => (*reason).to_owned(),
            Self::NotWritten(error) => format!("the candle presets were not saved: {error}"),
        }
    }
}

impl From<SaveRefusal> for PresetError {
    fn from(refusal: SaveRefusal) -> Self {
        Self::Refused(refusal.message())
    }
}

/// Why a file entry was set aside at load instead of listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetAside {
    Refused(SaveRefusal),
    /// The name trims to one the file already lists.
    Duplicate,
}

impl SetAside {
    /// The stable word the load warning carries.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Refused(SaveRefusal::BadName) => "bad_name",
            Self::Refused(SaveRefusal::BuiltInName) => "built_in_name",
            Self::Refused(SaveRefusal::Full) => "list_full",
            Self::Duplicate => "duplicate_name",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Resolved {
    /// The candles change, the canvas stays.
    BuiltIn(CandlePreset),
    /// Candles and canvas.
    Custom(ChartStyle),
}

impl Resolved {
    #[must_use]
    pub fn apply_to(self, current: &ChartStyle) -> ChartStyle {
        match self {
            Self::BuiltIn(preset) => {
                let mut style = *current;
                style.apply_preset(preset);
                style
            }
            Self::Custom(style) => style,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct CandlePresetStore {
    presets: BTreeMap<String, ChartStyle>,
    /// File entries the load gate refused, under their raw key, written back
    /// untouched on every save.
    set_aside: BTreeMap<String, (SetAside, StyleFile)>,
}

impl CandlePresetStore {
    /// Load from `path`; empty when the file is missing, unreadable or from
    /// an unknown version, which is set aside first.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let parse = |text: &str| versioned_store::parse_versioned::<PresetsFile>(text, &FORMAT);
        match versioned_store::open(path, "Candle presets", parse).loaded() {
            Some(file) => {
                // The new-save gate; a name it would trim is listed trimmed.
                // Exact keys go first, so a padded twin is the one set aside.
                let mut store = Self::default();
                let (exact, padded): (Vec<_>, Vec<_>) = file
                    .presets
                    .into_iter()
                    .partition(|(name, _)| name.trim() == name);
                for (name, style) in exact.into_iter().chain(padded) {
                    let refusal = if store.presets.contains_key(name.trim()) {
                        Err(SetAside::Duplicate)
                    } else {
                        store
                            .insert(&name, style.clone().into())
                            .map_err(SetAside::Refused)
                    };
                    if let Err(why) = refusal {
                        tracing::warn!(
                            target: "quantick::app",
                            schema_version = 1_u8,
                            event_code = "CANDLE_PRESET_SET_ASIDE",
                            path = %path.display(),
                            name = %name,
                            reason = why.reason(),
                            action = "kept_in_file_not_listed",
                            "a candle preset in the file was not listed"
                        );
                        store.set_aside.insert(name, (why, style));
                    }
                }
                store
            }
            None => Self::default(),
        }
    }

    /// File entries the load set aside, by raw key; every save writes them back.
    pub fn set_aside(&self) -> impl Iterator<Item = (&str, SetAside)> {
        self.set_aside
            .iter()
            .map(|(name, (why, _))| (name.as_str(), *why))
    }

    /// Alphabetical.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.presets.keys().map(String::as_str)
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&ChartStyle> {
        self.presets.get(name.trim())
    }

    /// A built-in preset by label or log value, else a saved one by name.
    #[must_use]
    pub fn resolve(&self, name: &str) -> Option<Resolved> {
        CandlePreset::from_name(name)
            .map(Resolved::BuiltIn)
            .or_else(|| self.get(name).copied().map(Resolved::Custom))
    }

    /// The name the current look answers to: a saved look matching whole
    /// first, else a built-in whose candles match.
    #[must_use]
    pub fn matching(&self, style: &ChartStyle) -> Option<&str> {
        self.presets
            .iter()
            .find(|(_, saved)| **saved == style.snapshot())
            .map(|(name, _)| name.as_str())
            .or_else(|| CandlePreset::detect(&style.candles).map(CandlePreset::label))
    }

    /// Save `style` under `name`, replacing a look of that name. Returns the
    /// trimmed name it landed under.
    pub fn insert(&mut self, name: &str, style: ChartStyle) -> Result<String, SaveRefusal> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME_LEN {
            return Err(SaveRefusal::BadName);
        }
        if CandlePreset::from_name(name).is_some() {
            return Err(SaveRefusal::BuiltInName);
        }
        if self.presets.len() >= MAX_PRESETS && !self.presets.contains_key(name) {
            return Err(SaveRefusal::Full);
        }
        self.presets.insert(name.to_owned(), style.snapshot());
        Ok(name.to_owned())
    }

    pub fn remove(&mut self, name: &str) -> bool {
        self.presets.remove(name.trim()).is_some()
    }

    /// `insert`, then write the file; a failed write undoes the save.
    pub fn save_as(
        &mut self,
        path: &Path,
        name: &str,
        style: ChartStyle,
    ) -> Result<String, PresetError> {
        let before = self.clone();
        let name = self.insert(name, style)?;
        self.save(path).map_err(|error| {
            *self = before;
            PresetError::NotWritten(error.to_string())
        })?;
        Ok(name)
    }

    /// Forget `name` and write the file; a failed write puts it back.
    pub fn delete(&mut self, path: &Path, name: &str) -> Result<bool, PresetError> {
        let Some(style) = self.presets.remove(name.trim()) else {
            return Ok(false);
        };
        self.save(path).map_err(|error| {
            self.presets.insert(name.trim().to_owned(), style);
            PresetError::NotWritten(error.to_string())
        })?;
        Ok(true)
    }

    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        // Set-aside entries first, so a listed look under the same key wins.
        let presets = self
            .set_aside
            .iter()
            .map(|(name, (_, style))| (name.clone(), style.clone()))
            .chain(
                self.presets
                    .iter()
                    .map(|(name, style)| (name.clone(), StyleFile::from(style))),
            )
            .collect();
        let file = PresetsFile {
            version: FORMAT_VERSION,
            presets,
        };
        let written = toml::to_string_pretty(&file)
            .map_err(StoreError::parse)
            .and_then(|text| crate::atomic_write::atomic_write(path, text).map_err(StoreError::Io));
        if let Err(error) = &written {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "CANDLE_PRESETS_WRITE_FAILED",
                path = %path.display(),
                %error,
                action = "presets_not_saved",
                "could not save the candle presets"
            );
        }
        written
    }
}

/// The bundle section gate: why `text` is not a candle-presets file.
pub fn validate(text: &str) -> Result<(), StoreError> {
    versioned_store::validate::<PresetsFile>(text, &FORMAT, "candle-presets")
}

#[derive(Debug, Serialize, Deserialize)]
struct PresetsFile {
    version: u32,
    #[serde(default)]
    presets: BTreeMap<String, StyleFile>,
}

#[cfg(test)]
#[path = "candle_presets_inline_tests.rs"]
mod candle_presets_inline_tests;

#[cfg(test)]
#[path = "inheritance_tests.rs"]
mod inheritance_tests;
