//! Bubble settings per asset.
//!
//! An asset is what [`FeedConfig::bubble_asset`](crate::config::FeedConfig::bubble_asset)
//! names: a symbol, or a family of dated contracts (`WIN*`). Each keeps its own
//! bubble settings in [`ASSETS_FILE`] in the cockpit home, one entry only while
//! it differs from the declared look, so an updated preset still reaches every
//! untuned asset. The in-memory store is [`crate::bubble_asset_store`].

use crate::StoreError;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use quantick_orderflow::{HeatColours, HeatmapConfig, LaneFold};

use crate::bubble_presets::BubblePreset;
use crate::removed_looks::{self, SavedLook};
use crate::versioned_store::{self, Opened};

pub const ASSETS_FILE: &str = "bubble-assets.toml";

/// A file from another version is not read.
pub const FORMAT_VERSION: u32 = 1;
pub(crate) const FORMAT: versioned_store::Format = versioned_store::Format::only(FORMAT_VERSION);

mod l2;
pub use l2::L2Settings;

const fn format_version() -> u32 {
    FORMAT_VERSION
}

/// The bubbles layer's default, also read when an entry lacks `bubbles`.
/// Must equal `ChartLayer::Bubbles`'s in `quantick-layers`; the store's tests pin it.
pub const BUBBLES_LAYER_DEFAULT: bool = true;

const fn bubbles_layer_default() -> bool {
    BUBBLES_LAYER_DEFAULT
}

/// One asset's bubble settings.
///
/// Field order matters: TOML requires plain values before the `look` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetBubbles {
    /// The flow pane draws the aggression bubbles (the layer switch, per asset).
    #[serde(default = "bubbles_layer_default")]
    pub bubbles: bool,
    /// One aggression bubble per tick candle.
    #[serde(default)]
    pub candle_aggression: bool,
    /// The candles' FLOW bubbles leave the opening burst out of their scale.
    #[serde(default)]
    pub flow_ignore_opening: bool,
    /// A legacy closed side, worn as that view
    /// ([`BubbleLook::wear`](crate::bubble_look::BubbleLook::wear)). Written only
    /// for a closed tape the Tape layer has not saved yet; absent reads open.
    #[serde(default, skip_serializing_if = "LaneFold::is_open")]
    pub fold: LaneFold,
    /// The tape goes away while the market is closed. Absent reads on; on
    /// writes nothing.
    #[serde(
        default = "fold_market_closed_default",
        skip_serializing_if = "std::clone::Clone::clone"
    )]
    pub fold_market_closed: bool,
    /// The heat colours the trader chose. Absent follows the app config; a
    /// value this build does not know reads absent, and the file still loads.
    #[serde(
        default,
        deserialize_with = "known_colours",
        skip_serializing_if = "Option::is_none"
    )]
    pub heat_colours: Option<HeatColours>,
    /// Every panel value, named after the preset it started from.
    pub look: BubblePreset,
    /// The L2 tab's own settings; no look holds them.
    #[serde(default, skip_serializing_if = "L2Settings::is_default")]
    pub l2: L2Settings,
}

fn fold_market_closed_default() -> bool {
    true
}

fn known_colours<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<HeatColours>, D::Error> {
    let value = toml::Value::deserialize(deserializer)?;
    let known = HeatColours::deserialize(value.clone()).ok();
    if known.is_none() {
        tracing::warn!(target: "quantick::app", schema_version = 1_u8,
            event_code = "HEAT_COLOURS_UNKNOWN", name = %value,
            "no heat colours have this name; the asset follows the app config");
    }
    Ok(known)
}

impl AssetBubbles {
    /// The settings `preset` opens an asset on, before anything is changed.
    #[must_use]
    pub fn declared(preset: &BubblePreset, candle_aggression: bool) -> Self {
        let mut config = HeatmapConfig::default();
        preset.apply_to(&mut config);
        Self {
            bubbles: BUBBLES_LAYER_DEFAULT,
            candle_aggression,
            flow_ignore_opening: false,
            fold: LaneFold::Open,
            fold_market_closed: true,
            heat_colours: None,
            look: BubblePreset::capture(&preset.name, &config),
            l2: L2Settings::default(),
        }
    }
}

/// Field order matters: TOML requires plain values before the `assets` tables.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetBubblesFile {
    #[serde(default = "format_version")]
    pub version: u32,
    /// Keys config asset modes moved settings to, each move settled once.
    /// Absent when empty. A record beside [`FORMAT_VERSION`], not a new
    /// version: a version-1-only build ignores it rather than blanking the file.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub moved_keys: BTreeSet<String>,
    /// Assets whose "Save changes" is off; saving is on for every other.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub save_changes_off: BTreeSet<String>,
    #[serde(default)]
    pub assets: BTreeMap<String, AssetBubbles>,
}

impl Default for AssetBubblesFile {
    fn default() -> Self {
        Self {
            version: FORMAT_VERSION,
            moved_keys: BTreeSet::new(),
            save_changes_off: BTreeSet::new(),
            assets: BTreeMap::new(),
        }
    }
}

impl AssetBubblesFile {
    #[must_use]
    pub fn get(&self, asset: &str) -> Option<&AssetBubbles> {
        self.assets.get(asset)
    }

    #[must_use]
    pub fn saves_changes(&self, asset: &str) -> bool {
        !self.save_changes_off.contains(asset)
    }

    /// Reports whether the switch moved.
    pub fn set_save_changes(&mut self, asset: &str, on: bool) -> bool {
        if on {
            self.save_changes_off.remove(asset)
        } else {
            self.save_changes_off.insert(asset.to_owned())
        }
    }

    /// Store `current` for `asset`, or forget the entry when it equals
    /// `declared`. Reports whether the file changed.
    pub fn record(&mut self, asset: &str, current: &AssetBubbles, declared: &AssetBubbles) -> bool {
        if current == declared {
            return self.assets.remove(asset).is_some();
        }
        if self.assets.get(asset) == Some(current) {
            return false;
        }
        self.assets.insert(asset.to_owned(), current.clone());
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetSource {
    Stored,
    /// The preset the feed config declares for this asset.
    Declared,
    /// The presets file's active look: nothing is declared or stored.
    Default,
}

impl AssetSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stored => "stored",
            Self::Declared => "declared",
            Self::Default => "default",
        }
    }
}

/// Parse the store, sanitizing every look the way the presets file does.
///
/// # Errors
///
/// Returns the parser's message when the text is not a store of this version.
pub fn parse(text: &str) -> Result<AssetBubblesFile, StoreError> {
    let file: AssetBubblesFile = toml::from_str(text).map_err(StoreError::parse)?;
    if file.version != FORMAT_VERSION {
        return Err(StoreError::invalid(format!(
            "bubble assets file version {} is not {FORMAT_VERSION}",
            file.version
        )));
    }
    Ok(sanitized(file))
}

fn sanitized(mut file: AssetBubblesFile) -> AssetBubblesFile {
    for settings in file.assets.values_mut() {
        settings.look.sanitize();
    }
    file
}

/// Whether `text` is a store this build reads (the bundle import gate).
///
/// # Errors
///
/// Returns why it is not.
pub fn validate(text: &str) -> Result<(), StoreError> {
    parse(text).map(|_| ())
}

/// Render the store as the exact text a save writes.
///
/// # Errors
///
/// Returns the serializer's message.
pub fn render(file: &AssetBubblesFile) -> Result<String, StoreError> {
    let body = toml::to_string(file).map_err(StoreError::parse)?;
    Ok(format!("{FILE_HEADER}{body}"))
}

/// Read the store at `path`: empty when missing, or when unreadable or from
/// another version, which is set aside first ([`crate::versioned_store`]).
/// The reason comes back only when that file could not be set aside, so the
/// store keeps its edits in memory rather than write over it.
#[must_use]
pub fn load(path: &Path) -> (AssetBubblesFile, Option<String>) {
    let (file, unreadable, _) = load_with_removed(path);
    (file, unreadable)
}

/// What a store file holds that this build leaves out.
#[derive(Debug, Default)]
pub(crate) struct Removed {
    /// What each asset's saved look says beside its values.
    pub looks: BTreeMap<String, SavedLook>,
    /// A save over the file would drop something of it.
    pub drops: bool,
}

impl Removed {
    fn of(text: &str) -> Self {
        let mut removed = Self::default();
        let document = text.parse::<toml::Table>().unwrap_or_default();
        let assets = document.get("assets").and_then(toml::Value::as_table);
        for (key, asset) in assets.into_iter().flatten() {
            let Some(look) = asset.get("look") else {
                continue;
            };
            removed.drops |= removed_looks::holds_removed(look);
            removed.looks.insert(key.clone(), SavedLook::of(look));
        }
        removed
    }
}

/// Whether saving over the store file `text` would drop something of it.
pub(crate) fn holds_removed(text: &str) -> bool {
    Removed::of(text).drops
}

/// [`load`], with what the file holds that this build leaves out.
pub(crate) fn load_with_removed(path: &Path) -> (AssetBubblesFile, Option<String>, Removed) {
    let mut removed = Removed::default();
    let parse = |text: &str| {
        removed = Removed::of(text);
        versioned_store::parse_versioned(text, &FORMAT)
    };
    let (file, unreadable) = match versioned_store::open(path, "Bubble asset settings", parse) {
        Opened::Loaded(file) => (sanitized(file), None),
        Opened::Missing | Opened::SetAside(_) => (AssetBubblesFile::default(), None),
        Opened::Refused => (AssetBubblesFile::default(), versioned_store::notice(path)),
    };
    (file, unreadable, removed)
}

/// Write the store to `path` through a temporary sibling, creating its
/// folder when missing.
///
/// # Errors
///
/// Returns a human-readable message when it cannot be written.
pub fn save_to(path: &Path, file: &AssetBubblesFile) -> Result<(), StoreError> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| StoreError::io(parent.display().to_string(), error))?;
    }
    crate::atomic_write::atomic_write(path, render(file)?)
        .map_err(|error| StoreError::io(path.display().to_string(), error))
}

const FILE_HEADER: &str = "\
# quantick — bubble settings per asset, written by the app.
#
# One entry per asset whose bubble settings were changed from the look the
# feed config declares for it (`symbol_bubble_presets` in feeds.toml). Delete
# an entry and that asset opens on its declared look again. An asset listed
# in `save_changes_off` keeps what is changed on screen for the session only.

";
