//! A separately authored chart surface, resolved once beside the application theme.
use crate::{ColorValue, ResolvedTheme, ThemeDocument, ThemeError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BookmapOverride {
    pub candle_fill_opacity: Option<f32>,
    pub candle_outline_width: Option<f32>,
    pub candle_outline_opacity: Option<f32>,
    pub candle_wick_opacity: Option<f32>,
    /// Whether the pane's drawing labels sit on a plate; absent, the root
    /// theme's answer.
    #[serde(default)]
    pub drawing_label_plates: Option<bool>,
    #[serde(default)]
    pub colors: BTreeMap<String, ColorValue>,
    /// The pane's own plot inks; the root theme's are never inherited here.
    #[serde(default)]
    pub plot_ink: BTreeMap<String, BTreeMap<String, ColorValue>>,
    #[serde(default)]
    pub footprint_heat: crate::heat::HeatOverride,
}

impl BookmapOverride {
    pub(crate) fn resolve(&self, parent: &ResolvedTheme) -> Result<ResolvedTheme, ThemeError> {
        // Reuse the root validation contract, including RGB-only style boundaries.
        // No nested surface is authored or resolved here.
        ThemeDocument {
            version: 1,
            name: parent.name.clone(),
            dark: parent.dark,
            candle_fill_opacity: self.candle_fill_opacity,
            candle_outline_width: self.candle_outline_width,
            candle_outline_opacity: self.candle_outline_opacity,
            candle_wick_opacity: self.candle_wick_opacity,
            chart_time_grid: None,
            drawing_label_plates: self.drawing_label_plates,
            chart_axes: None,
            colors: self.colors.clone(),
            plot_ink: self.plot_ink.clone(),
            typography: BTreeMap::new(),
            footprint_heat: self.footprint_heat.clone(),
            orderflow: Default::default(),
            bookmap: None,
            title_strip: None,
            lit_flow: None,
        }
        .resolve_with(Some(parent))
        .map_err(|error| ThemeError::new(format!("bookmap.{}", error.field), error.message))
    }
}

impl ResolvedTheme {
    /// Missing surface overrides preserve version-1 authored themes' inheritance.
    pub fn bookmap(&self) -> &Self {
        self.bookmap.as_deref().unwrap_or(self)
    }
}

#[cfg(test)]
#[path = "bookmap_tests.rs"]
mod bookmap_tests;
