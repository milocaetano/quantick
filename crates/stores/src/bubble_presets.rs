//! Named, versioned presets for the aggression-bubble panel.
//!
//! A preset is the "aggression bubbles" panel's look captured under a name,
//! stored in the tracked [`PRESETS_PATH`]. Resolution: the `QUANTICK_BUBBLES`
//! path, then [`PRESETS_PATH`] relative to the working directory. The file adds
//! looks to the shipped ones or overrides one of the same name. A broken
//! presets file is not fatal: the shipped presets are used and the parse error
//! is returned for the caller to show and log.

use crate::StoreError;
use crate::removed_looks::{self, SavedLook, is_removed_look};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use quantick_orderflow::{
    BubbleStyle, HeatmapConfig, LiveLaneStyle, OldTapeFold,
    config::{DEFAULT_BUBBLE_CLUSTER_MS, DEFAULT_BUBBLE_DUST_MERGE_MS, DEFAULT_BUBBLE_REGION_MS},
};

pub(crate) mod keep;

/// Tracked presets file, read and written relative to the working directory.
pub const PRESETS_PATH: &str = "config/bubbles.toml";

/// Resolve an operator override without duplicating the document's default.
#[must_use]
pub fn operator_path(override_path: Option<&std::ffi::OsStr>) -> PathBuf {
    override_path.map_or_else(|| PathBuf::from(PRESETS_PATH), PathBuf::from)
}

/// Load the operator's optional path through the standard fallback policy.
#[must_use]
pub fn load_operator(
    override_path: Option<&std::ffi::OsStr>,
) -> (BubblePresetFile, PresetSource, Option<String>) {
    load_from(override_path.map(PathBuf::from))
}

/// Write `file` where the operator's optional path resolves ([`operator_path`]).
///
/// # Errors
///
/// As [`save_to`].
pub fn save_operator(
    override_path: Option<&std::ffi::OsStr>,
    file: &BubblePresetFile,
) -> Result<PathBuf, StoreError> {
    save_to(operator_path(override_path), file)
}

/// Built-in presets, compiled in so the app works with no external file.
const EMBEDDED_DEFAULT: &str = include_str!("../../ui-egui/config/bubbles.toml");

/// The built-in presets, parsed once.
#[must_use]
pub fn shipped() -> &'static BubblePresetFile {
    static SHIPPED: OnceLock<BubblePresetFile> = OnceLock::new();
    SHIPPED.get_or_init(embedded)
}

/// The shipped active look: what a view wears when its presets file has no
/// active one.
#[must_use]
pub fn opening_look() -> BubblePreset {
    let shipped = shipped();
    shipped
        .get(&shipped.active)
        .cloned()
        .unwrap_or_else(|| BubblePreset::capture(String::new(), &HeatmapConfig::default()))
}

const fn default_cluster_ms() -> i64 {
    DEFAULT_BUBBLE_CLUSTER_MS
}

const fn default_dust_merge_ms() -> i64 {
    DEFAULT_BUBBLE_DUST_MERGE_MS
}

const fn default_region_rows() -> u32 {
    1
}

const fn default_region_ms() -> i64 {
    DEFAULT_BUBBLE_REGION_MS
}

const fn default_true() -> bool {
    true
}

const fn default_volume_dot_full_quantity() -> f64 {
    quantick_orderflow::DEFAULT_VOLUME_DOT_FULL_QUANTITY
}

/// One named snapshot of the aggression-bubble panel's *appearance*, never
/// whether the layer draws: a presets file can never turn capture on.
///
/// Field order matters: TOML requires plain values before tables, so the
/// tables `bubbles` and `live_lane` stay at the end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BubblePreset {
    /// Unique name shown in the picker.
    pub name: String,
    /// Absent in historical files means the historical Bookmap palette.
    #[serde(default = "quantick_orderflow::config::theme::PaletteChoice::legacy")]
    pub palette: quantick_orderflow::config::theme::PaletteChoice,
    /// Window clustering compatible prints, in ms.
    #[serde(default = "default_cluster_ms")]
    pub cluster_ms: i64,
    /// Window over which prints too small to read fold together, in ms.
    #[serde(default = "default_dust_merge_ms")]
    pub dust_merge_ms: i64,
    /// Fold closed bars into one two-sided bubble per price range.
    #[serde(default)]
    pub candle_summary: bool,
    /// Bubbles draw as volume dots. Every look read from a file reads true,
    /// whatever it says or lacks.
    #[serde(default)]
    pub overlap_merge: bool,
    /// Contracts a volume dot holds at the largest radius.
    #[serde(default = "default_volume_dot_full_quantity")]
    pub volume_dot_full_quantity: f64,
    /// The full size is still to be read from the market once; absent is on.
    #[serde(default = "default_true")]
    pub volume_dot_auto_full: bool,
    /// Exclude the first recorded native burst from the automatic reference,
    /// keeping its executions. Absent is off.
    #[serde(default)]
    pub volume_dot_ignore_opening_burst_in_scale: bool,
    /// Height of one aggression region in price rows; one (the default) is off.
    #[serde(default = "default_region_rows")]
    pub region_rows: u32,
    /// Window of one regional fold, in ms.
    #[serde(default = "default_region_ms")]
    pub region_ms: i64,
    #[serde(default)]
    pub bubbles: BubbleStyle,
    /// Optional tick-chart sphere appearance. Absent preserves regional FLOW.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick_bubbles: Option<quantick_orderflow::TickBubbleStyle>,
    /// How the live lane looks, never whether its layers draw.
    #[serde(default)]
    pub live_lane: LiveLaneStyle,
}

impl BubblePreset {
    #[must_use]
    pub fn capture(name: impl Into<String>, config: &HeatmapConfig) -> Self {
        Self {
            name: name.into(),
            palette: config.palette,
            cluster_ms: config.bubble_cluster_ms,
            dust_merge_ms: config.bubble_dust_merge_ms,
            candle_summary: config.bubble_candle_summary,
            overlap_merge: config.volume_dots.enabled,
            volume_dot_full_quantity: config.volume_dots.full_quantity,
            volume_dot_auto_full: config.volume_dots.auto_full,
            volume_dot_ignore_opening_burst_in_scale: config
                .volume_dots
                .ignore_opening_burst_in_scale,
            region_rows: config.bubble_region_rows,
            region_ms: config.bubble_region_ms,
            bubbles: config.bubbles.clone(),
            tick_bubbles: config.volume_dots.tick_bubbles,
            live_lane: LiveLaneStyle {
                // A look records none of the tape's visibility: defaults are
                // written, never the live switches.
                enabled: LiveLaneStyle::default().enabled,
                show_depth: LiveLaneStyle::default().show_depth,
                show_aggressions: LiveLaneStyle::default().show_aggressions,
                fold_market_closed: LiveLaneStyle::default().fold_market_closed,
                market_hold: LiveLaneStyle::default().market_hold,
                old_tape_fold: LiveLaneStyle::default().old_tape_fold,
                drag_close: None,
                pane_set: false,
                ..config.live_lane.clone()
            },
        }
    }

    /// Capture the visible palette as an authored whole look. Explicit RGB overrides stay explicit.
    pub fn capture_look(
        name: impl Into<String>,
        config: &HeatmapConfig,
        appearance: &quantick_appearance::orderflow::OrderflowAppearance,
    ) -> Self {
        let mut captured = Self::capture(name, config);
        if captured.palette == quantick_orderflow::config::theme::PaletteChoice::Inherited {
            captured.palette =
                quantick_orderflow::config::theme::PaletteChoice::Snapshot(*appearance);
        }
        captured
    }

    /// Apply this preset over `config`, touching nothing outside the panel —
    /// and never a layer's own switch, on either pane.
    pub fn apply_to(&self, config: &mut HeatmapConfig) {
        config.palette = self.palette;
        config.bubble_cluster_ms = self.cluster_ms;
        config.bubble_dust_merge_ms = self.dust_merge_ms;
        config.bubble_candle_summary = self.candle_summary;
        config.volume_dots = quantick_orderflow::VolumeDotStyle {
            tick_bubbles: self.tick_bubbles,
            enabled: self.overlap_merge,
            full_quantity: quantick_orderflow::sane_volume_dot_full_quantity(
                self.volume_dot_full_quantity,
            ),
            auto_full: self.volume_dot_auto_full,
            ignore_opening_burst_in_scale: self.volume_dot_ignore_opening_burst_in_scale,
        };
        config.bubble_region_rows = self.region_rows;
        config.bubble_region_ms = self.region_ms;
        config.bubbles = self.bubbles.clone();
        // Keep the lane's visibility: choosing a look never switches layers.
        let visibility = (
            config.live_lane.enabled,
            config.live_lane.show_depth,
            config.live_lane.show_aggressions,
            config.live_lane.fold_market_closed,
            config.live_lane.market_hold,
            config.live_lane.drag_close,
        );
        let hand = (config.live_lane.pane_set, config.live_lane.shut_by_drag);
        config.live_lane = self.live_lane.clone();
        config.live_lane.enabled = visibility.0;
        config.live_lane.show_depth = visibility.1;
        config.live_lane.show_aggressions = visibility.2;
        config.live_lane.fold_market_closed = visibility.3;
        config.live_lane.market_hold = visibility.4;
        config.live_lane.drag_close = visibility.5;
        config.live_lane.pane_set = hand.0;
        // The Tape's switch stays with the pane, and so does why it is off.
        // A tape-only look's mark is its Trail's, and stays the look's.
        if hand.0 && !visibility.0 && !config.live_lane.tape_only {
            config.live_lane.shut_by_drag = hand.1;
        }
        // Only the bubble look may carry an old file's closed tape out, once.
        config.live_lane.old_tape_fold = OldTapeFold::default();
    }
}

impl BubblePreset {
    /// Clamp every stored number into the range the panel can set.
    pub(crate) fn sanitize(&mut self) {
        self.overlap_merge = true;
        self.cluster_ms = self
            .cluster_ms
            .clamp(0, quantick_orderflow::config::MAX_BUBBLE_CLUSTER_MS);
        self.dust_merge_ms = self
            .dust_merge_ms
            .clamp(0, quantick_orderflow::config::MAX_BUBBLE_DUST_MERGE_MS);
        self.volume_dot_full_quantity =
            quantick_orderflow::sane_volume_dot_full_quantity(self.volume_dot_full_quantity);
        self.region_rows = self
            .region_rows
            .clamp(1, quantick_orderflow::config::MAX_BUBBLE_REGION_ROWS);
        self.region_ms = self
            .region_ms
            .clamp(0, quantick_orderflow::config::MAX_BUBBLE_REGION_MS);
        self.bubbles.sanitize();
        if let Some(tick) = &mut self.tick_bubbles {
            tick.sanitize();
        }
        self.live_lane.sanitize();
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct BubblePresetFile {
    /// Name of the preset the panel opens on. Empty means the shipped one; a
    /// removed look's stays as the file has it ([`Self::opening_on`]).
    #[serde(default)]
    pub active: String,
    /// The file's own, in file order; [`Self::looks`] adds the shipped ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub presets: Vec<BubblePreset>,
}

impl BubblePresetFile {
    /// Spend the old closed tape the preset under `name` was read with: whether it
    /// had one, which only the first ask hears. Never written, so a save drops it.
    pub(crate) fn spend_old_tape_fold(&mut self, name: &str) -> bool {
        let preset = self.presets.iter_mut().find(|preset| preset.name == name);
        preset.is_some_and(|preset| std::mem::take(&mut preset.live_lane.old_tape_fold.0))
    }

    /// The file's own preset under `name`.
    #[must_use]
    pub fn own(&self, name: &str) -> Option<&BubblePreset> {
        self.presets.iter().find(|preset| preset.name == name)
    }

    /// The file's own preset under `name`, else the shipped one.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&BubblePreset> {
        self.own(name).or_else(|| shipped().own(name))
    }

    /// The Trail spheres of the look under `name`: its own, else the shipped
    /// look's, which a copy saved before the look carried any still offers.
    #[must_use]
    pub fn tick_spheres(&self, name: &str) -> Option<quantick_orderflow::TickBubbleStyle> {
        let own = self.own(name).and_then(|look| look.tick_bubbles);
        own.or_else(|| shipped().own(name)?.tick_bubbles)
    }

    /// Every look there is: the file's own, then the shipped ones it lacks.
    pub fn looks(&self) -> impl Iterator<Item = &BubblePreset> {
        let shipped = shipped().presets.iter();
        let lacking = shipped.filter(|look| self.own(&look.name).is_none());
        self.presets.iter().chain(lacking)
    }

    /// What an asset no feed declares a look for opens on: the active preset,
    /// or `venue`, its venue's shipped look, where the active one was removed.
    #[must_use]
    pub(crate) fn opening_on(&self, venue: &str) -> BubblePreset {
        let removed = is_removed_look(&self.active);
        let look = self.get(if removed { venue } else { &self.active });
        look.cloned().unwrap_or_else(opening_look)
    }

    /// Store `preset`, replacing any with the same name.
    pub fn upsert(&mut self, preset: BubblePreset) {
        match self
            .presets
            .iter_mut()
            .find(|stored| stored.name == preset.name)
        {
            Some(stored) => *stored = preset,
            None => self.presets.push(preset),
        }
    }

    /// Remove `name`, reporting whether it existed.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.presets.len();
        self.presets.retain(|preset| preset.name != name);
        if self.active == name {
            self.active.clear();
        }
        self.presets.len() != before
    }

    /// Drop nameless or duplicate presets; clamp the rest, never drop them.
    /// An active name that finds nothing is cleared, unless its look was removed.
    fn sanitize(&mut self) {
        let mut seen: Vec<String> = Vec::with_capacity(self.presets.len());
        self.presets.retain_mut(|preset| {
            preset.name = preset.name.trim().to_owned();
            if preset.name.is_empty() || seen.contains(&preset.name) {
                return false;
            }
            seen.push(preset.name.clone());
            preset.sanitize();
            true
        });
        let active = std::mem::take(&mut self.active).trim().to_owned();
        if is_removed_look(&active) || self.get(&active).is_some() {
            self.active = active;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetSource {
    /// An explicit path from `QUANTICK_BUBBLES`, read by the launch root.
    EnvPath(PathBuf),
    /// [`PRESETS_PATH`] relative to the working directory.
    WorkingDir(PathBuf),
    Embedded,
}

impl std::fmt::Display for PresetSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EnvPath(path) | Self::WorkingDir(path) => write!(f, "{}", path.display()),
            Self::Embedded => write!(f, "<built-in>"),
        }
    }
}

/// Parse presets from TOML text, sanitizing what survives. The removed looks
/// are taken out first, so nothing in them can refuse the file.
///
/// # Errors
///
/// Returns the parser's message when the text is not a valid presets file.
pub fn parse(text: &str) -> Result<BubblePresetFile, StoreError> {
    let mut document: toml::Table = toml::from_str(text).map_err(StoreError::parse)?;
    let mut removed = Vec::new();
    let presets = document.get_mut("presets");
    if let Some(presets) = presets.and_then(toml::Value::as_array_mut) {
        presets.retain(|preset| {
            removed.extend(removed_name(preset).map(str::to_owned));
            removed_name(preset).is_none()
        });
    }
    // Read from the text where nothing was taken out: its errors name the line.
    let file = if removed.is_empty() {
        toml::from_str(text)
    } else {
        document.try_into()
    };
    let mut file: BubblePresetFile = file.map_err(StoreError::parse)?;
    file.sanitize();
    if !removed.is_empty() || is_removed_look(&file.active) {
        tracing::info!(target: "quantick::app", schema_version = 1_u8,
            event_code = "BUBBLE_PRESET_RETIRED", presets = removed.join(", "),
            active = file.active.as_str(), action = "skip_presets",
            "the presets file still holds removed bubble looks; they are not offered");
    }
    for (name, saved) in presets_asking_for_removed(text) {
        if let Some(made) = file.presets.iter_mut().find(|preset| preset.name == name) {
            keep::redraw_made_look(made, &saved);
        }
    }
    Ok(file)
}

/// Whether the presets file `text` is from before a look or a drawing it holds
/// was removed: it is copied aside before the first save over it.
fn holds_removed(text: &str) -> bool {
    let document = text.parse::<toml::Table>().unwrap_or_default();
    let active = document.get("active").and_then(toml::Value::as_str);
    active.is_some_and(|name| is_removed_look(name.trim()))
        || preset_tables(text).iter().any(removed_looks::holds_removed)
}

/// The tables of `text`'s presets.
fn preset_tables(text: &str) -> Vec<toml::Value> {
    let document = text.parse::<toml::Table>().unwrap_or_default();
    let presets = document.get("presets").and_then(toml::Value::as_array);
    presets.cloned().unwrap_or_default()
}

/// The name of `preset`, a preset's table, if it is a removed look: skipped
/// when read, kept in the file by a save.
fn removed_name(preset: &toml::Value) -> Option<&str> {
    let name = preset.get("name")?.as_str()?.trim();
    is_removed_look(name).then_some(name)
}

/// Each preset of `text` that asks for removed drawings, by name.
fn presets_asking_for_removed(text: &str) -> Vec<(String, SavedLook)> {
    let asking = preset_tables(text).into_iter().filter_map(|preset| {
        let saved = SavedLook::of(&preset);
        let name = preset.get("name")?.as_str()?.trim().to_owned();
        (!saved.asks.is_empty()).then_some((name, saved))
    });
    asking.collect()
}

/// The built-in presets. Validated by a test, so this never fails in practice.
#[must_use]
pub fn embedded() -> BubblePresetFile {
    parse(EMBEDDED_DEFAULT).unwrap_or_default()
}

/// What a view reads with no presets file: none of the trader's own, which a
/// save then writes alone.
fn no_file() -> BubblePresetFile {
    BubblePresetFile {
        active: shipped().active.clone(),
        presets: Vec::new(),
    }
}

/// Load presets from `explicit` or [`PRESETS_PATH`], else the shipped ones
/// alone. When an external file exists but fails to read or parse, returns
/// the shipped presets with source `Embedded` and the error to surface.
#[must_use]
pub fn load_from(explicit: Option<PathBuf>) -> (BubblePresetFile, PresetSource, Option<String>) {
    let (path, source): (PathBuf, fn(PathBuf) -> PresetSource) = match explicit {
        Some(path) => (path, PresetSource::EnvPath),
        None => (PathBuf::from(PRESETS_PATH), PresetSource::WorkingDir),
    };
    if !path.is_file() {
        return (no_file(), PresetSource::Embedded, None);
    }
    let failure = |message: String| (no_file(), PresetSource::Embedded, Some(message));
    match std::fs::read_to_string(&path) {
        Ok(text) => match parse(&text) {
            Ok(file) => {
                report_retired_keys(&text, &path);
                (file, source(path), None)
            }
            Err(message) => failure(format!("{}: {message}", path.display())),
        },
        Err(error) => failure(format!("cannot read {}: {error}", path.display())),
    }
}

/// Retired keys paired with what replaced them. Serde ignores them so old
/// files load; they are reported at load so the change is not silent.
const RETIRED_KEYS: [(&str, &str); 1] = [("show_consumption_front", "crown")];

/// Retired keys the presets read from this text assign, as
/// `(retired, replacement)`.
#[must_use]
pub fn retired_keys(text: &str) -> Vec<(&'static str, &'static str)> {
    let mut read = preset_tables(text);
    read.retain(|preset| removed_name(preset).is_none());
    let assigns = |key: &str| {
        let mut bubbles = read.iter().filter_map(|preset| preset.get("bubbles"));
        bubbles.any(|bubbles| bubbles.get(key).is_some())
    };
    RETIRED_KEYS
        .into_iter()
        .filter(|(retired, _)| assigns(retired))
        .collect()
}

pub fn report_retired_keys(text: &str, path: &Path) {
    for (retired, replacement) in retired_keys(text) {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "BUBBLE_PRESET_KEY_RETIRED",
            file = %path.display(),
            retired,
            replacement,
            action = "using_replacement",
            "a bubble preset still sets a retired key; what replaced it is drawn"
        );
    }
}

/// Write `file` to `path`, creating the parent directory when missing. The
/// removed looks the file there holds stay in it, value for value.
///
/// # Errors
///
/// A human-readable message when the file cannot be serialized or written, or
/// when the one there cannot be read: it may hold looks to keep.
pub fn save_to(path: PathBuf, file: &BubblePresetFile) -> Result<PathBuf, StoreError> {
    quantick_workspace::write_refusal::guard_write(&path)?;
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| StoreError::io(format!("{}", parent.display()), error))?;
    }
    let mut text = render(file)?;
    let old = match std::fs::read_to_string(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        old => {
            old.map_err(|error| StoreError::io(format!("cannot read {}", path.display()), error))?
        }
    };
    let mut kept = preset_tables(&old);
    kept.retain(|preset| removed_name(preset).is_some());
    if !kept.is_empty() {
        let kept = toml::Table::from_iter([("presets".to_owned(), kept.into())]);
        text.push('\n');
        text.push_str(&toml::to_string(&kept).map_err(StoreError::parse)?);
    }
    if holds_removed(&old) {
        removed_looks::back_up(&path, holds_removed)?;
    }
    crate::atomic_write::atomic_write(&path, text)
        .map_err(|error| StoreError::io(format!("{}", path.display()), error))?;
    Ok(path)
}

/// The exact text a save writes; tested so a save yields a readable diff.
fn render(file: &BubblePresetFile) -> Result<String, StoreError> {
    let body = toml::to_string(file).map_err(StoreError::parse)?;
    Ok(format!("{PRESET_FILE_HEADER}{body}"))
}

const PRESET_FILE_HEADER: &str = "\
# quantick — aggression bubble presets.
#
# Written by the \"aggression bubbles\" panel (save), and safe to edit by hand:
# this file is the versioned record of how the tape is read. See README.md in
# this folder.
# `active` names the look an asset opens on when its feed declares none
# (feeds.toml); every asset then keeps its own settings, saved per asset in the
# cockpit home, and a save here never changes `active`. Colour overrides are optional
# `[r, g, b]` triples; leave them out to follow the chart theme.

";

#[cfg(test)]
#[path = "bubble_presets_tests.rs"]
mod bubble_presets_tests;
