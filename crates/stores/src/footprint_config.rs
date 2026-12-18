//! The footprint layer's tunables: imbalance ratio and
//! its min-qty floor (adaptive by default: a percentile of what is printing), the
//! stack length of a zone, the POC line and the extreme ratio badges.
//!
//! Resolution: `QUANTICK_FOOTPRINT`, then `./config/footprint.toml`, then defaults.
//! A missing file *is* the defaults; an unreadable one is logged and ignored.
//! An unusable in-app settings file is also set aside first
//! ([`crate::versioned_store`]), so the next save does not replace it.

use crate::StoreError;
use std::path::{Path, PathBuf};

use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive as _, ToPrimitive as _};
use serde::{Deserialize, Serialize};

use crate::versioned_store;

pub const FOOTPRINT_FILE: &str = "config/footprint.toml";
/// Where the in-app edits persist. Separate from `config/footprint.toml`, a
/// hand-written preset the app must never rewrite.
pub const SETTINGS_FILE: &str = "footprint-settings.toml";
/// Bumped on breaking layout changes; a newer version is left alone, an older
/// one migrated. v2 moved the knobs under a `[config]` table, the shape presets
/// share.
const SETTINGS_VERSION: u32 = 2;
pub(crate) const SETTINGS_FORMAT: versioned_store::Format = versioned_store::Format {
    current: SETTINGS_VERSION,
    oldest: 1,
    migrate: migrate_settings,
};

/// v1 → v2: every knob moves from the top level into `[config]`, under the
/// same name; a knob v1 did not write keeps its default by absence.
fn migrate_settings(from: u32, raw: &mut toml::Table) -> Result<(), StoreError> {
    if from != 1 {
        return versioned_store::no_step(from, raw);
    }
    let version = raw.remove("version");
    let knobs = std::mem::take(raw);
    raw.extend(version.map(|version| ("version".to_owned(), version)));
    raw.insert("config".to_owned(), toml::Value::Table(knobs));
    Ok(())
}

pub use quantick_chart::footprint_style::{
    CANDLE_LANE_PX, COMPACT_FROM_PX_RANGE, CandleTreatment, DETAIL_SCALE_RANGE,
    DETAILED_FROM_PX_RANGE, FootprintConfig, FootprintStyle, NUMBER_ROW_PX_RANGE,
    PROFILE_ROW_PX_RANGE, SLOT_GAP_PX, StylePlate,
};

/// The file's shape and the canonical serde form of a config (preset, named
/// presets, settings file). Every field optional: an absent knob keeps its
/// default, so a one-line file changes one knob and older files still load.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct FootprintFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imbalance_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imbalance_min_qty: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stacked_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_row_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number_row_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail_scale: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compact_from_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detailed_from_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_poc: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extreme_ratio_badge: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge_min_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_numbers: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_delta_totals: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cluster_show_total: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cluster_bevel: Option<bool>,
}

/// A config as the canonical serde shape: the inverse of [`resolve`].
#[must_use]
pub fn to_file(config: &FootprintConfig) -> FootprintFile {
    FootprintFile {
        style: Some(config.style.id().to_owned()),
        imbalance_ratio: config.imbalance_ratio.to_f64(),
        imbalance_min_qty: config.imbalance_min_qty.and_then(|qty| qty.to_f64()),
        stacked_count: Some(config.stacked_count),
        profile_row_px: Some(f64::from(config.profile_row_px)),
        number_row_px: Some(f64::from(config.number_row_px)),
        detail_scale: Some(f64::from(config.detail_scale)),
        compact_from_px: Some(f64::from(config.compact_from_px)),
        detailed_from_px: Some(f64::from(config.detailed_from_px)),
        show_poc: Some(config.show_poc),
        extreme_ratio_badge: Some(config.extreme_ratio_badge),
        badge_min_ratio: config.badge_min_ratio.to_f64(),
        show_numbers: Some(config.show_numbers),
        show_delta_totals: Some(config.show_delta_totals),
        cluster_show_total: Some(config.cluster_show_total),
        cluster_bevel: Some(config.cluster_bevel),
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct SettingsFile {
    version: u32,
    config: FootprintFile,
}

/// Parse a footprint-settings file, reporting why it is not one. The gate a
/// bundle section goes through.
pub fn validate_settings(text: &str) -> Result<(), StoreError> {
    versioned_store::validate::<SettingsFile>(text, &SETTINGS_FORMAT, "footprint-settings")
}

fn parse_settings(text: &str) -> Result<SettingsFile, versioned_store::Unusable> {
    versioned_store::parse_versioned(text, &SETTINGS_FORMAT)
}

/// The launch-time preset file: the operator's explicit one (a capture
/// pointing at another preset; the window reads it), else [`FOOTPRINT_FILE`]
/// in the launch directory.
#[must_use]
pub fn preset_path(explicit: Option<std::ffi::OsString>) -> PathBuf {
    explicit.map_or_else(|| PathBuf::from(FOOTPRINT_FILE), PathBuf::from)
}

/// Resolve the config for this run: the preset file, then the user's in-app edits
/// on top. See the [module docs](self).
#[must_use]
/// `preset` is the launch-time preset file; the window resolves it, since only the
/// window reads the environment.
pub fn load(settings: &Path, preset: &Path) -> FootprintConfig {
    match versioned_store::open(settings, "Footprint settings", parse_settings).loaded() {
        Some(file) => resolve(file.config),
        None => load_preset(preset),
    }
}

/// Persist the in-app edits (temp sibling + rename).
pub fn save(settings: &Path, config: &FootprintConfig) {
    let file = SettingsFile {
        version: SETTINGS_VERSION,
        config: to_file(config),
    };
    let Ok(text) = toml::to_string_pretty(&file) else {
        return;
    };
    if let Err(error) = crate::atomic_write::atomic_write(settings, text) {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "FOOTPRINT_SETTINGS_WRITE_FAILED",
            path = %settings.display(),
            %error,
            action = "settings_not_saved",
            "could not save the footprint settings"
        );
    }
}

/// The preset half of [`load`]: file > defaults, tolerant.
pub fn load_preset(path: &Path) -> FootprintConfig {
    let Ok(text) = std::fs::read_to_string(path) else {
        return FootprintConfig::default();
    };
    match toml::from_str::<FootprintFile>(&text) {
        Ok(file) => resolve(file),
        Err(error) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "FOOTPRINT_CONFIG_UNREADABLE",
                path = %path.display(),
                %error,
                action = "keeping_default_footprint_config",
                "footprint config is unreadable"
            );
            FootprintConfig::default()
        }
    }
}

/// Apply the file over the defaults, refusing values that would break the
/// signals' meaning (a ratio under 1 inverts the test; a stack of 1 is not a stack).
pub fn resolve(file: FootprintFile) -> FootprintConfig {
    let defaults = FootprintConfig::default();
    let detailed_from_px = clamped_px(file.detailed_from_px, &DETAILED_FROM_PX_RANGE)
        .unwrap_or(defaults.detailed_from_px);
    let compact_from_px = clamped_px(file.compact_from_px, &COMPACT_FROM_PX_RANGE)
        .unwrap_or(defaults.compact_from_px);
    let config = FootprintConfig {
        // An unknown style token keeps the default rather than failing the config.
        style: file
            .style
            .as_deref()
            .and_then(FootprintStyle::from_id)
            .unwrap_or(defaults.style),
        imbalance_ratio: file
            .imbalance_ratio
            .and_then(Decimal::from_f64)
            .filter(|ratio| *ratio >= Decimal::ONE)
            .unwrap_or(defaults.imbalance_ratio),
        imbalance_min_qty: file
            .imbalance_min_qty
            .and_then(Decimal::from_f64)
            .filter(|qty| *qty >= Decimal::ZERO),
        stacked_count: file
            .stacked_count
            .filter(|count| *count >= 2)
            .unwrap_or(defaults.stacked_count),
        profile_row_px: clamped_px(file.profile_row_px, &PROFILE_ROW_PX_RANGE)
            .unwrap_or(defaults.profile_row_px),
        number_row_px: clamped_px(file.number_row_px, &NUMBER_ROW_PX_RANGE)
            .unwrap_or(defaults.number_row_px),
        detail_scale: clamped_px(file.detail_scale, &DETAIL_SCALE_RANGE)
            .unwrap_or(defaults.detail_scale),
        compact_from_px,
        detailed_from_px,
        show_poc: file.show_poc.unwrap_or(defaults.show_poc),
        extreme_ratio_badge: file
            .extreme_ratio_badge
            .unwrap_or(defaults.extreme_ratio_badge),
        badge_min_ratio: file
            .badge_min_ratio
            .and_then(Decimal::from_f64)
            .filter(|ratio| *ratio >= Decimal::ONE)
            .unwrap_or(defaults.badge_min_ratio),
        show_numbers: file.show_numbers.unwrap_or(defaults.show_numbers),
        show_delta_totals: file.show_delta_totals.unwrap_or(defaults.show_delta_totals),
        cluster_show_total: file
            .cluster_show_total
            .unwrap_or(defaults.cluster_show_total),
        cluster_bevel: file.cluster_bevel.unwrap_or(defaults.cluster_bevel),
    };
    // Compact past Detailed keeps its value; see `effective_compact_from_px`.
    config
}

/// A pixel width (or the detail scale) clamped to `range`; `None` when absent or
/// not a number, so the default stands.
fn clamped_px(value: Option<f64>, range: &std::ops::RangeInclusive<f32>) -> Option<f32> {
    value
        .map(|px| (px as f32).clamp(*range.start(), *range.end()))
        .filter(|px| px.is_finite())
}

#[cfg(test)]
#[path = "footprint_config_tests.rs"]
mod footprint_config_tests;
