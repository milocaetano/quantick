//! Named input setups the trader saves per indicator and picks again.
//!
//! A preset names the whole input set of one indicator *kind*. A versioned
//! TOML (override with `QUANTICK_INDICATOR_PRESETS`), read once at startup,
//! written on every change via temp file and rename; anything unreadable is
//! set aside and ignored. Values persist as [`SavedInput`]s in declaration order; "Default"
//! is not stored, it is the script's declared defaults.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::indicator_state::{SavedInput, SavedKind};
use crate::versioned_store;

/// In the durable cockpit home.
pub const PRESETS_FILE: &str = "indicator-presets.toml";
/// Bumped on breaking layout changes; unknown versions are ignored.
const FORMAT_VERSION: u32 = 1;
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
        let parse = |text: &str| {
            versioned_store::parse_versioned::<PresetsFile>(
                text,
                &versioned_store::Format::only(FORMAT_VERSION),
            )
        };
        let Some(file) = versioned_store::open(path, "Indicator presets", parse).loaded() else {
            return Self::default();
        };
        let mut store = Self {
            presets: file.presets,
        };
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

    pub fn save(&self, path: &Path) {
        let file = PresetsFile {
            version: FORMAT_VERSION,
            presets: self.presets.clone(),
        };
        let Ok(text) = toml::to_string_pretty(&file) else {
            return;
        };
        if let Err(error) = crate::atomic_write::atomic_write(path, text) {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "INDICATOR_PRESETS_WRITE_FAILED",
                path = %path.display(),
                %error,
                action = "presets_not_saved",
                "could not save the indicator presets"
            );
        }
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
pub fn validate(text: &str) -> Result<(), String> {
    let file: PresetsFile = toml::from_str(text).map_err(|error| error.to_string())?;
    if file.version == FORMAT_VERSION {
        Ok(())
    } else {
        Err(format!(
            "indicator-presets format version {} (this build reads {FORMAT_VERSION})",
            file.version
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch store per test thread, as the window's own `cfg!(test)`
    /// path used to give.
    fn default_path() -> std::path::PathBuf {
        crate::scratch::thread_dir("indicator-presets").join(PRESETS_FILE)
    }

    fn copilot() -> SavedKind {
        SavedKind::Script {
            name: "copilot.pine".to_owned(),
        }
    }

    fn choppy() -> Vec<SavedInput> {
        vec![SavedInput::Int(120), SavedInput::Float(4.5)]
    }

    #[test]
    fn presets_round_trip_through_disk() {
        let path = default_path();
        let mut store = PresetStore::default();
        assert!(store.insert(&copilot(), "choppy day", choppy()));
        assert!(store.insert(
            &SavedKind::native("native.ema"),
            "fast",
            vec![SavedInput::Int(9)]
        ));
        store.save(&path);

        let loaded = PresetStore::load(&path);
        assert_eq!(
            loaded.names_for(&copilot()).collect::<Vec<_>>(),
            ["choppy day"],
            "a Copilot preset never offers itself to an EMA"
        );
        assert_eq!(loaded.get(&copilot(), "choppy day"), Some(&choppy()[..]));
        assert_eq!(
            loaded.get(&SavedKind::native("native.ema"), "fast"),
            Some(&[SavedInput::Int(9)][..])
        );
        std::fs::remove_file(&path).ok();
    }

    /// The presets a trader saved for their EMA are addressed by kind, and
    /// before the native catalog that kind was spelled `native_ema` in the
    /// file. Losing the mapping would not error — it would quietly show an
    /// empty preset menu on an indicator that has presets, which is worse.
    #[test]
    fn presets_saved_before_the_catalog_still_belong_to_their_native() {
        let path = default_path();
        std::fs::write(
            &path,
            "version = 1

             [[presets]]
kind = \"native_ema\"
name = \"fast\"

             [[presets.inputs]]
type = \"int\"
value = 9

             [[presets]]
kind = \"native_cvd\"
name = \"plain\"
inputs = []
",
        )
        .unwrap();

        let loaded = PresetStore::load(&path);
        assert_eq!(
            loaded
                .names_for(&SavedKind::native("native.ema"))
                .collect::<Vec<_>>(),
            ["fast"],
            "the old spelling names the catalog's EMA"
        );
        assert_eq!(
            loaded.get(&SavedKind::native("native.ema"), "fast"),
            Some(&[SavedInput::Int(9)][..])
        );
        assert_eq!(
            loaded
                .names_for(&SavedKind::native("native.cvd"))
                .collect::<Vec<_>>(),
            ["plain"]
        );
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn a_missing_or_unusable_file_costs_no_chart_and_is_kept() {
        let count = |path: &Path| PresetStore::load(path).names_for(&copilot()).count();
        assert_eq!(count(&default_path()), 0);
        crate::versioned_store::fixture::assert_kept_through_a_save(
            &default_path(),
            |path| assert_eq!(count(path), 0),
            |path| PresetStore::default().save(path),
        );
    }

    #[test]
    fn names_are_trimmed_and_bounded_and_the_store_refuses_to_evict() {
        let mut store = PresetStore::default();
        assert!(!store.insert(&copilot(), "   ", choppy()), "blank name");
        assert!(
            !store.insert(&copilot(), &"x".repeat(MAX_NAME_LEN + 1), choppy()),
            "a name too long to show"
        );
        assert!(store.insert(&copilot(), "  spaced  ", choppy()));
        assert_eq!(store.names_for(&copilot()).collect::<Vec<_>>(), ["spaced"]);

        for i in 0..MAX_PRESETS_PER_KIND {
            store.insert(&copilot(), &format!("p{i}"), choppy());
        }
        assert!(store.is_full(&copilot()));
        assert!(
            !store.insert(&copilot(), "one more", choppy()),
            "no eviction"
        );
        assert!(
            store.insert(&copilot(), "p0", vec![SavedInput::Int(1)]),
            "overwriting an existing name still works when full"
        );
        assert!(
            store.insert(
                &SavedKind::native("native.ema"),
                "ema",
                vec![SavedInput::Int(9)]
            ),
            "another kind's shelf is not full"
        );
        assert!(store.remove(&copilot(), "p0"));
        assert!(!store.remove(&copilot(), "p0"));
    }
}
