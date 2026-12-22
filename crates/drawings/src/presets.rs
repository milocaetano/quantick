//! Persistent storage of custom drawing presets.
//!
//! One versioned TOML file holds, per tool id, the named payload exports and
//! the explicit "default for new objects" choice. A file this build cannot
//! read leaves the store empty and is never written over.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use quantick_appearance::{ChartSurface, Ground};

use crate::{DrawingStyle, PresetHost};

/// The file's name inside the durable cockpit home.
pub const PRESETS_FILE: &str = "quantick-drawing-presets.toml";
/// Version this build writes and the only one it reads.
pub const STORE_FORMAT_VERSION: u32 = 1;

/// The common style, as it goes to disk, field by field so a human can read
/// and edit the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct StoredStyle {
    /// `#rrggbb`, the notation every other config in this repo uses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color: Option<String>,
    /// Exact renderer bytes for translucent styles; never mislabel them as straight RGB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color_premultiplied: Option<[u8; 4]>,
    width_px: f32,
    fill_alpha: u8,
}

impl StoredStyle {
    fn from_style(style: DrawingStyle) -> Self {
        let [red, green, blue, alpha] = style.color.to_array();
        Self {
            color: (alpha == 255).then(|| format!("#{red:02x}{green:02x}{blue:02x}")),
            color_premultiplied: (alpha != 255).then_some(style.color.to_array()),
            width_px: style.width_px,
            fill_alpha: style.fill_alpha,
        }
    }

    /// A hand-edited colour that does not parse is no style at all, so the
    /// built-in start applies rather than a silently different colour.
    fn to_style(&self) -> Option<DrawingStyle> {
        let color = if let Some(rgba) = self.color_premultiplied {
            quantick_appearance::PremultipliedRgba::from_premultiplied(rgba)
        } else {
            let hex = self.color.as_ref()?.strip_prefix('#')?;
            if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
            quantick_appearance::PremultipliedRgba::from_rgb(channel(0)?, channel(2)?, channel(4)?)
        };
        Some(DrawingStyle {
            color,
            width_px: self
                .width_px
                .clamp(crate::MIN_DRAWING_WIDTH_PX, crate::MAX_DRAWING_WIDTH_PX),
            fill_alpha: self.fill_alpha.min(crate::MAX_DRAWING_FILL_ALPHA),
        })
    }
}

/// Per-tool slot: named presets, the default-for-new choice and the saved
/// defaults. `BTreeMap` keeps the file diff-stable across saves.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct ToolPresets {
    #[serde(default)]
    presets: BTreeMap<String, toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default: Option<String>,
    /// Optional, so older files and builds still read: the version stays put.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    style: Option<StoredStyle>,
    /// The tool's configuration for new objects: an opaque payload export, read
    /// back by `import_preset`. Optional like `style`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    config: Option<toml::Value>,
    /// `style` and `config` are the light ground's; these the dark's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dark_style: Option<StoredStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dark_config: Option<toml::Value>,
}

impl ToolPresets {
    fn style(&self, ground: Ground) -> &Option<StoredStyle> {
        match ground {
            Ground::Light => &self.style,
            Ground::Dark => &self.dark_style,
        }
    }
    fn style_mut(&mut self, ground: Ground) -> &mut Option<StoredStyle> {
        match ground {
            Ground::Light => &mut self.style,
            Ground::Dark => &mut self.dark_style,
        }
    }
    fn config(&self, ground: Ground) -> &Option<toml::Value> {
        match ground {
            Ground::Light => &self.config,
            Ground::Dark => &self.dark_config,
        }
    }
    fn config_mut(&mut self, ground: Ground) -> &mut Option<toml::Value> {
        match ground {
            Ground::Light => &mut self.config,
            Ground::Dark => &mut self.dark_config,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct StoreFile {
    version: u32,
    /// Whether the defaults are kept per ground. In a file without grounds,
    /// the first theme this store sees decides which ground they belong to.
    #[serde(default)]
    grounds: bool,
    #[serde(default)]
    tools: BTreeMap<String, ToolPresets>,
}

/// Parse a drawing-presets file, reporting why it is not one: the gate a
/// bundle section goes through.
pub fn validate(text: &str) -> Result<(), PresetFileError> {
    parse(text).map(|_| ())
}

/// The version is read first: another one may hold a shape this build does
/// not know, and is still a version refusal rather than an unreadable file.
fn parse(text: &str) -> Result<StoreFile, PresetFileError> {
    let unparsable = |error: toml::de::Error| PresetFileError::Unparsable(error.to_string());
    let raw: toml::Table = toml::from_str(text).map_err(unparsable)?;
    let version = raw.get("version").and_then(toml::Value::as_integer);
    match version.and_then(|version| u32::try_from(version).ok()) {
        Some(version) if version != STORE_FORMAT_VERSION => Err(PresetFileError::Version(version)),
        _ => toml::from_str(text).map_err(unparsable),
    }
}

/// Why a text is not a drawing-presets file this build reads.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PresetFileError {
    /// The text does not parse; carries the parser's reason.
    #[error("{0}")]
    Unparsable(String),
    /// The file's format version is not the one this build reads.
    #[error("drawing-presets format version {0} (this build reads {STORE_FORMAT_VERSION})")]
    Version(u32),
}

/// The app-side [`PresetHost`]: an in-memory copy of the preset file that
/// writes itself back after every mutation (never on the frame path).
#[derive(Debug)]
pub struct PresetStore {
    theme: Option<(u64, quantick_appearance::ResolvedTheme)>,
    path: PathBuf,
    tools: BTreeMap<String, ToolPresets>,
    /// See [`StoreFile::grounds`].
    grounds: bool,
    /// The file there is one this build cannot read, so no save may reach it.
    keep_file: bool,
}

impl PresetStore {
    /// Revision-gated snapshot; never changes existing objects or saved defaults.
    pub fn sync_theme(&mut self, appearance: &quantick_appearance::Appearance) {
        if self.theme.as_ref().map(|(revision, _)| *revision) != Some(appearance.revision()) {
            self.theme = Some((appearance.revision(), appearance.resolved().clone()));
        }
        if !self.grounds {
            self.adopt_ungrounded_defaults(appearance.resolved().ground(ChartSurface::Paper));
        }
    }

    /// Give the defaults of a file from before grounds to the time chart's
    /// ground under the opening theme: they load as light's and move if dark.
    fn adopt_ungrounded_defaults(&mut self, ground: Ground) {
        self.grounds = true;
        let legacy = |slot: &ToolPresets| slot.style.is_some() || slot.config.is_some();
        if !self.tools.values().any(legacy) {
            return;
        }
        if ground == Ground::Dark {
            for slot in self.tools.values_mut() {
                slot.dark_style = slot.dark_style.take().or(slot.style.take());
                slot.dark_config = slot.dark_config.take().or(slot.config.take());
            }
        }
        self.persist();
    }

    /// Load the store, empty when the file is missing or cannot be used; the
    /// latter is reported and the file is then never written.
    #[must_use]
    pub fn load_from(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let read = match std::fs::read_to_string(&path) {
            Ok(text) => parse(&text).map(Some).map_err(|error| error.to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        };
        let keep_file = read.is_err();
        let file = read.unwrap_or_else(|error| {
            tracing::warn!(
                path = %path.display(),
                %error,
                "drawing preset file cannot be used; starting empty and leaving it as it is"
            );
            None
        });
        let (tools, grounds) =
            file.map_or((BTreeMap::new(), true), |file| (file.tools, file.grounds));
        Self {
            path,
            tools,
            grounds,
            keep_file,
            theme: None,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    fn persist(&self) {
        if self.keep_file || quantick_workspace::write_refusal::guard_write(&self.path).is_err() {
            return;
        }
        let file = StoreFile {
            version: STORE_FORMAT_VERSION,
            grounds: true,
            tools: self.tools.clone(),
        };
        match toml::to_string_pretty(&file) {
            Ok(text) => {
                if let Err(error) = quantick_workspace::durable_file::replace(&self.path, text) {
                    tracing::warn!(
                        path = %self.path.display(),
                        %error,
                        "could not save drawing presets"
                    );
                }
            }
            Err(error) => {
                tracing::warn!(%error, "could not serialize drawing presets");
            }
        }
    }
}

impl PresetHost for PresetStore {
    fn theme(&self) -> Option<&quantick_appearance::ResolvedTheme> {
        self.theme.as_ref().map(|(_, theme)| theme)
    }
    fn theme_revision(&self) -> u64 {
        self.theme.as_ref().map_or(0, |(revision, _)| *revision)
    }
    fn custom_preset_names(&self, tool_id: &str) -> Vec<String> {
        self.tools
            .get(tool_id)
            .map(|slot| slot.presets.keys().cloned().collect())
            .unwrap_or_default()
    }

    fn load_custom_preset(&self, tool_id: &str, name: &str) -> Option<toml::Value> {
        self.tools.get(tool_id)?.presets.get(name).cloned()
    }

    fn save_custom_preset(
        &mut self,
        tool_id: &str,
        name: &str,
        value: toml::Value,
        overwrite: bool,
    ) -> bool {
        let slot = self.tools.entry(tool_id.to_owned()).or_default();
        if slot.presets.contains_key(name) && !overwrite {
            return false;
        }
        slot.presets.insert(name.to_owned(), value);
        self.persist();
        true
    }

    fn delete_custom_preset(&mut self, tool_id: &str, name: &str) {
        if let Some(slot) = self.tools.get_mut(tool_id) {
            slot.presets.remove(name);
            // Objects that already copied the default's values keep them.
            if slot.default.as_deref() == Some(name) {
                slot.default = None;
            }
            self.persist();
        }
    }

    fn default_preset(&self, tool_id: &str) -> Option<String> {
        let slot = self.tools.get(tool_id)?;
        let name = slot.default.clone()?;
        // A dangling default (preset deleted by hand) is no default.
        slot.presets.contains_key(&name).then_some(name)
    }

    fn set_default_preset(&mut self, tool_id: &str, name: Option<String>) {
        let slot = self.tools.entry(tool_id.to_owned()).or_default();
        slot.default = name;
        self.persist();
    }

    fn default_style(&self, tool_id: &str, ground: Ground) -> Option<DrawingStyle> {
        self.tools.get(tool_id)?.style(ground).as_ref()?.to_style()
    }

    fn set_default_style(&mut self, tool_id: &str, ground: Ground, style: Option<DrawingStyle>) {
        let slot = self.tools.entry(tool_id.to_owned()).or_default();
        *slot.style_mut(ground) = style.map(StoredStyle::from_style);
        self.persist();
    }

    fn default_config(&self, tool_id: &str, ground: Ground) -> Option<toml::Value> {
        self.tools.get(tool_id)?.config(ground).clone()
    }

    fn set_default_config(&mut self, tool_id: &str, ground: Ground, value: Option<toml::Value>) {
        let slot = self.tools.entry(tool_id.to_owned()).or_default();
        *slot.config_mut(ground) = value;
        self.persist();
    }

    fn has_default_config(&self, tool_id: &str, ground: Ground) -> bool {
        self.tools
            .get(tool_id)
            .is_some_and(|slot| slot.config(ground).is_some())
    }
}

#[cfg(test)]
#[path = "presets_inline_tests.rs"]
mod presets_inline_tests;

#[cfg(test)]
#[path = "appearance_tests.rs"]
mod appearance_tests;

#[cfg(test)]
#[path = "presets_ground_tests.rs"]
mod ground_tests;
