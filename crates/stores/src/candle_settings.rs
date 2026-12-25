//! One candle editor sitting and its named looks, and the chart settings
//! window that holds the sitting open, shared by UI and control.
use crate::candle_presets::{CandlePresetStore, PresetError, Resolved};
use quantick_chart::pane_style::{StyleEditor, StyleTarget};
use quantick_chart::style::{CandlePreset, ChartStyle, StyleEdit};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A tab of the chart settings window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChartSettingsTab {
    /// Candle and canvas appearance, with its presets.
    #[default]
    Candles,
    /// The focused chart's footprint knobs, with their presets.
    Footprint,
}

impl ChartSettingsTab {
    /// Every tab, in the order the window shows them.
    pub const ALL: [Self; 2] = [Self::Candles, Self::Footprint];

    /// The tab's caption.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Candles => "Candles",
            Self::Footprint => "Footprint",
        }
    }
}

/// The chart settings window: whether it is up, on which tab, and the pane
/// its editor is pinned to. Opening starts a candle sitting; closing ends it.
#[derive(Default)]
pub struct ChartSettingsSession {
    pub open: bool,
    pub tab: ChartSettingsTab,
    pub editor: StyleEditor,
}
impl ChartSettingsSession {
    pub fn open(
        &mut self,
        tab: ChartSettingsTab,
        target: Option<StyleTarget>,
        style: ChartStyle,
        candles: &mut CandleSettings,
    ) {
        if target.is_some_and(|target| self.editor.pin(target)) {
            candles.end();
        }
        self.open = true;
        self.tab = tab;
        candles.begin(style);
    }
    pub fn close(&mut self, candles: &mut CandleSettings) {
        self.open = false;
        self.editor.last_target = self.editor.target.or(self.editor.last_target);
        self.editor.target = None;
        self.editor.stale = false;
        candles.end();
    }
}

pub struct CandleSettings {
    edit: StyleEdit,
    presets: CandlePresetStore,
    path: PathBuf,
}
impl CandleSettings {
    pub fn open(path: PathBuf) -> Self {
        Self {
            edit: StyleEdit::default(),
            presets: CandlePresetStore::load(&path),
            path,
        }
    }
    pub fn begin(&mut self, current: ChartStyle) {
        self.edit.begin(current);
    }
    pub fn end(&mut self) {
        self.edit.end();
    }
    pub fn in_sitting(&self) -> bool {
        self.edit.opened_on().is_some()
    }
    pub fn reset(&self, current: &ChartStyle) -> Option<ChartStyle> {
        self.edit.reset(current)
    }
    pub fn apply(
        &self,
        name: &str,
        current: &ChartStyle,
    ) -> Option<(ChartStyle, Option<CandlePreset>)> {
        let resolved = self.presets.resolve(name)?;
        let preset = match resolved {
            Resolved::BuiltIn(preset) => Some(preset),
            Resolved::Custom(_) => None,
        };
        Some((resolved.apply_to(current), preset))
    }
    pub fn save(&mut self, name: &str, style: ChartStyle) -> Result<String, PresetError> {
        self.presets.save_as(&self.path, name, style)
    }
    pub fn saved(&self, name: &str) -> Option<ChartStyle> {
        self.presets.get(name).copied()
    }
    pub fn delete(&mut self, name: &str) -> Result<bool, PresetError> {
        self.presets.delete(&self.path, name)
    }
    pub fn matching(&self, style: &ChartStyle) -> Option<String> {
        self.presets.matching(style).map(str::to_owned)
    }
    pub fn custom_names(&self) -> Vec<String> {
        self.presets.names().map(str::to_owned).collect()
    }
    pub fn reload_presets(&mut self) {
        self.presets = CandlePresetStore::load(&self.path);
    }
}
