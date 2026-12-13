//! The window's title strip (logo, market tabs, `+`, menu and window
//! buttons), resolved once beside the application theme. A theme may dress it
//! in other inks than its own: Light keeps the order-flow slate with Dark's.
use crate::{ColorValue, ResolvedTheme, ThemeDocument, ThemeError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TitleStripOverride {
    #[serde(default)]
    pub colors: BTreeMap<String, ColorValue>,
}

impl TitleStripOverride {
    pub(crate) fn resolve(&self, parent: &ResolvedTheme) -> Result<ResolvedTheme, ThemeError> {
        ThemeDocument {
            version: 1,
            name: parent.name.clone(),
            dark: parent.dark,
            candle_fill_opacity: None,
            candle_outline_width: None,
            candle_outline_opacity: None,
            candle_wick_opacity: None,
            chart_time_grid: None,
            drawing_label_plates: None,
            chart_axes: None,
            colors: self.colors.clone(),
            plot_ink: BTreeMap::new(),
            typography: BTreeMap::new(),
            footprint_heat: Default::default(),
            orderflow: Default::default(),
            bookmap: None,
            title_strip: None,
            lit_flow: None,
        }
        .resolve_with(Some(parent))
        .map_err(|error| ThemeError::new(format!("title_strip.{}", error.field), error.message))
    }
}

impl ResolvedTheme {
    /// The strip's palette; a theme without the section paints it in its own.
    pub fn title_strip(&self) -> &Self {
        self.title_strip.as_deref().unwrap_or(self)
    }
}

#[cfg(test)]
#[path = "title_strip_tests.rs"]
mod title_strip_tests;
