//! Each asset's tab icon (`symbol_icons`): a glyph and a disc colour. An asset
//! the config does not name wears its first letter on a neutral disc.

use crate::StoreError;
use serde::Deserialize;

use super::{FeedConfig, declared};

/// The most characters an icon's glyph takes: one letter or sign fits a
/// 16 pt disc, two at a squeeze.
pub const ICON_GLYPH_MAX_CHARS: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetIcon {
    /// What the disc shows: `"B"`, `"Ξ"`, `"$"`.
    pub glyph: String,
    /// The disc's colour, `#RRGGBB`.
    pub colour: String,
}

impl AssetIcon {
    /// The colour as RGB, when it is `#RRGGBB`.
    #[must_use]
    pub fn rgb(&self) -> Option<[u8; 3]> {
        let hex = self.colour.strip_prefix('#')?;
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
        Some([byte(0)?, byte(2)?, byte(4)?])
    }
}

impl FeedConfig {
    /// `symbol`'s icon on this feed, glyph and RGB: the exact key, else the
    /// longest family pattern; `None` when no key names it.
    #[must_use]
    pub fn asset_icon(&self, symbol: &str) -> Option<(&str, [u8; 3])> {
        let (_, icon) = declared(&self.symbol_icons, symbol)?;
        Some((icon.glyph.as_str(), icon.rgb()?))
    }

    pub(super) fn validate_icons(&self) -> Result<(), StoreError> {
        for (symbol, icon) in &self.symbol_icons {
            let id = &self.id;
            if !self
                .symbols
                .iter()
                .any(|offered| super::key_matches(symbol, offered))
            {
                return Err(StoreError::invalid(format!(
                    "feed '{id}' sets an icon for symbol '{symbol}', which matches none of \
                     the symbols it offers"
                )));
            }
            let chars = icon.glyph.chars().count();
            if !(1..=ICON_GLYPH_MAX_CHARS).contains(&chars) {
                return Err(StoreError::invalid(format!(
                    "feed '{id}' gives '{symbol}' an icon glyph of {chars} characters; a glyph \
                     is 1 to {ICON_GLYPH_MAX_CHARS}"
                )));
            }
            if icon.rgb().is_none() {
                return Err(StoreError::invalid(format!(
                    "feed '{id}' gives '{symbol}' the icon colour '{}', which is not #RRGGBB",
                    icon.colour
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "icons_tests.rs"]
mod icons_tests;
