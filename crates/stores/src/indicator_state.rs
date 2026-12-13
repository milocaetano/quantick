//! `indicators-state.toml` — the active indicator set, persisted.
//!
//! A versioned TOML (override with `QUANTICK_INDICATORS_STATE`), loaded once
//! at startup. Scripts are referenced by library name, built-ins by kind, so
//! no source text is embedded. An unknown version or unreadable file is set
//! aside ([`crate::versioned_store`]) and starts empty, never half-read.

use crate::StoreError;
use serde::{Deserialize, Serialize};

use crate::versioned_store;

use quantick_indicators::{InputValue, Rgba8, SourceId};

use quantick_chart::indicator_style::PlotOverride;

/// In the durable cockpit home.
pub const STATE_FILE: &str = "indicators-state.toml";
/// Bumped on breaking layout changes; unknown versions start empty.
const FORMAT_VERSION: u32 = 1;
pub(crate) const FORMAT: versioned_store::Format = versioned_store::Format::only(FORMAT_VERSION);

pub use quantick_workspace::indicator_document::{
    SavedIndicator, SavedInput, SavedKind, SavedPlotStyle,
};

pub trait SavedInputExt {
    fn from_value(value: &InputValue) -> Self;
    fn to_value(&self) -> Option<InputValue>;
}
pub trait SavedPlotStyleExt {
    fn from_override(over: PlotOverride) -> Self;
    fn to_override(self) -> PlotOverride;
}
const WIDTH_DECIMALS: f64 = 100.0;
impl SavedInputExt for SavedInput {
    fn from_value(value: &InputValue) -> Self {
        match value {
            InputValue::Int(v) => SavedInput::Int(*v),
            InputValue::Float(v) => SavedInput::Float(*v),
            InputValue::Bool(v) => SavedInput::Bool(*v),
            InputValue::Color(c) => SavedInput::Color([c.r, c.g, c.b, c.a]),
            InputValue::Str(s) => SavedInput::Str(s.clone()),
            InputValue::Source(s) => SavedInput::Source(s.as_str().to_owned()),
        }
    }

    /// An unknown source name yields `None`: the worker falls back to the
    /// input's declared default.
    fn to_value(&self) -> Option<InputValue> {
        Some(match self {
            SavedInput::Int(v) => InputValue::Int(*v),
            SavedInput::Float(v) => InputValue::Float(*v),
            SavedInput::Bool(v) => InputValue::Bool(*v),
            SavedInput::Color([r, g, b, a]) => InputValue::Color(Rgba8::new(*r, *g, *b, *a)),
            SavedInput::Str(s) => InputValue::Str(s.clone()),
            SavedInput::Source(name) => InputValue::Source(
                SourceId::ALL
                    .into_iter()
                    .find(|source| source.as_str() == name)?,
            ),
        })
    }
}
impl SavedPlotStyleExt for SavedPlotStyle {
    fn from_override(over: PlotOverride) -> Self {
        Self {
            visible: over.visible,
            color: over.color.map(|c| [c.r, c.g, c.b, c.a]),
            width: over
                .width
                .map(|px| (f64::from(px) * WIDTH_DECIMALS).round() / WIDTH_DECIMALS),
        }
    }

    fn to_override(self) -> PlotOverride {
        PlotOverride {
            visible: self.visible,
            color: self.color.map(|[r, g, b, a]| Rgba8::new(r, g, b, a)),
            #[allow(clippy::cast_possible_truncation)]
            width: self.width.map(|px| px as f32),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StateFile {
    version: u32,
    #[serde(default)]
    indicators: Vec<SavedIndicator>,
}

/// The bundle section gate: why `text` is not an indicator-state file.
pub fn validate(text: &str) -> Result<(), StoreError> {
    versioned_store::validate::<StateFile>(text, &FORMAT, "indicator-state")
}

/// Load the saved set; empty when missing, unreadable or from an unknown
/// version, which is set aside first (reported, never half-read).
#[must_use]
pub fn load(path: &std::path::Path) -> Vec<SavedIndicator> {
    let parse = |text: &str| versioned_store::parse_versioned(text, &FORMAT);
    versioned_store::open(path, "Indicator state", parse)
        .loaded()
        .map(|file: StateFile| file.indicators)
        .unwrap_or_default()
}

/// Write the saved set. The app only reads this file (to migrate into
/// layouts); migration tests write it.
pub fn save(path: &std::path::Path, indicators: &[SavedIndicator]) {
    let file = StateFile {
        version: FORMAT_VERSION,
        indicators: indicators.to_vec(),
    };
    match toml::to_string_pretty(&file) {
        Ok(text) => {
            if let Err(error) = crate::atomic_write::atomic_write(path, text) {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "INDICATOR_STATE_WRITE_FAILED",
                    path = %path.display(),
                    %error,
                    action = "state_not_saved",
                    "could not save the indicator state"
                );
            }
        }
        Err(error) => tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "INDICATOR_STATE_WRITE_FAILED",
            %error,
            action = "state_not_saved",
            "could not serialize the indicator state"
        ),
    }
}

#[cfg(test)]
#[path = "indicator_state_tests.rs"]
mod indicator_state_tests;
