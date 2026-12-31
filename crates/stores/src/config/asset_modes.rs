//! Per-asset modes the config switches on (`symbol_asset_modes`), beside
//! the bubble presets: no symbol, feed id or provider in code decides them.

use crate::StoreError;
use quantick_sources::plugin::PluginManifest;
use serde::Deserialize;

use super::{AppConfig, BubbleAsset, FeedConfig, declared};

/// What an asset gets only because the config switches it on, for it or for
/// every symbol its feed declares: tick-chart spheres sized in its own
/// quantity unit, under a saved-look key of its feed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetMode {
    /// What a quantity on this asset counts (`"BTC"`).
    pub quantity_unit: String,
    /// The key the asset's saved look lives under. Absent, `<feed id>:<symbol>`,
    /// so one venue's market never shares a look with another's.
    #[serde(default)]
    pub look_key: Option<String>,
}

impl FeedConfig {
    /// `symbol`'s asset when this feed switches a mode on for it: the mode's
    /// key and this feed's declared look, never another feed's.
    pub(super) fn mode_asset(&self, symbol: &str) -> Option<BubbleAsset> {
        let (_, mode) = declared(&self.symbol_asset_modes, symbol)?;
        Some(BubbleAsset {
            key: mode
                .look_key
                .clone()
                .unwrap_or_else(|| format!("{}:{symbol}", self.id)),
            preset: self
                .declared_asset(symbol)
                .and_then(|asset| asset.preset)
                .or_else(|| self.bubble_preset.clone()),
            mode: Some(mode.clone()),
        })
    }

    /// The asset of a symbol this feed offers and declares nothing for, when
    /// it names no feed-wide look but opens every symbol it does declare on
    /// one look, with a mode: that look, in the asset's own units, under its
    /// own name. A family key declares its family alone, so it says nothing
    /// of others.
    pub(super) fn like_the_declared(&self, symbol: &str) -> Option<BubbleAsset> {
        let look = self.symbol_bubble_presets.values().next()?;
        let offered = self.symbols.iter().any(|offered| offered == symbol);
        let alike = self.symbol_bubble_presets.iter().all(|(key, other)| {
            other == look
                && !key.ends_with(super::SYMBOL_FAMILY_WILDCARD)
                && self.symbol_asset_modes.contains_key(key)
        });
        (offered && alike && self.bubble_preset.is_none()).then(|| BubbleAsset {
            key: symbol.to_owned(),
            preset: Some(look.clone()),
            mode: Some(AssetMode {
                quantity_unit: "units".to_owned(),
                look_key: Some(symbol.to_owned()),
            }),
        })
    }

    pub(super) fn validate_asset_modes(&self) -> Result<(), StoreError> {
        for (symbol, mode) in &self.symbol_asset_modes {
            if !self
                .symbols
                .iter()
                .any(|offered| super::key_matches(symbol, offered))
            {
                return Err(StoreError::invalid(format!(
                    "feed '{}' switches an asset mode on for symbol '{symbol}', which matches \
                     none of the symbols it offers",
                    self.id
                )));
            }
            if mode.quantity_unit.trim().is_empty() {
                return Err(StoreError::invalid(format!(
                    "feed '{}' names an empty quantity_unit for symbol '{symbol}'",
                    self.id
                )));
            }
            if mode
                .look_key
                .as_ref()
                .is_some_and(|key| key.trim().is_empty())
            {
                return Err(StoreError::invalid(format!(
                    "feed '{}' names an empty look_key for symbol '{symbol}'",
                    self.id
                )));
            }
        }
        Ok(())
    }
}

impl AppConfig {
    /// `symbol`'s asset in a tab on `feed_id` when a mode is switched on for
    /// it, or for every symbol its feed declares: decided by the feed that
    /// offers the symbol (the tab's when it does, else the first that does). An unstyled plugin shares an offering
    /// feed's mode for the same contract.
    pub(super) fn mode_asset(&self, feed_id: &str, symbol: &str) -> Option<BubbleAsset> {
        let tab_feed = self.feed(feed_id);
        let offers = |feed: &&FeedConfig| feed.symbols.iter().any(|offered| offered == symbol);
        let feed = tab_feed
            .filter(offers)
            .or_else(|| self.feeds.iter().find(offers))
            .or(tab_feed)?;
        let alike = || feed.like_the_declared(symbol);
        feed.mode_asset(symbol).or_else(alike).or_else(|| {
            if feed.plugin_id.is_none()
                || feed.declared_asset(symbol).is_some()
                || feed.bubble_preset.is_some()
            {
                return None;
            }
            self.feeds
                .iter()
                .filter(|other| other.id != feed.id && other.symbols.iter().any(|s| s == symbol))
                .find_map(|other| other.mode_asset(symbol))
        })
    }

    /// The asset whose saved look lives under `key`: an offered symbol's when
    /// one is filed there, mode included; else what the key's own symbol
    /// declares, with no mode, for a key no offered symbol reads any more.
    pub(crate) fn asset_saved_under(&self, key: &str) -> BubbleAsset {
        let offered = self.feeds.iter().find_map(|feed| {
            let assets = feed
                .symbols
                .iter()
                .map(|symbol| self.bubble_asset(&feed.id, symbol));
            assets.into_iter().find(|asset| asset.key == key)
        });
        offered.unwrap_or_else(|| {
            let (feed, symbol) = key.split_once(':').unwrap_or(("", key));
            let named = self.bubble_asset(feed, symbol);
            BubbleAsset {
                mode: named.mode.filter(|_| named.key == key),
                ..named
            }
        })
    }

    /// The provider of the asset whose saved look lives under `key`: the feed that
    /// offers a symbol filed there, else the one the key names, else the one
    /// declaring the key's symbol.
    pub(crate) fn manifest_saved_under(&self, key: &str) -> Option<&PluginManifest> {
        let files = |feed: &&FeedConfig| {
            let mut offered = feed.symbols.iter();
            offered.any(|symbol| self.bubble_asset(&feed.id, symbol).key == key)
        };
        let (named, symbol) = key.split_once(':').unwrap_or(("", key));
        self.feeds
            .iter()
            .find(files)
            .or_else(|| self.feed(named))
            .or_else(|| {
                let mut feeds = self.feeds.iter();
                feeds.find(|feed| feed.declared_asset(symbol).is_some())
            })
            .map(FeedConfig::manifest)
    }

    /// Every saved-look key a mode moved: `(mode key, key without the mode)` for each
    /// offered symbol whose two differ; a store migrates each move once.
    #[must_use]
    pub fn moved_asset_keys(&self) -> Vec<(String, String)> {
        let mut moved = Vec::new();
        for feed in &self.feeds {
            for symbol in &feed.symbols {
                let Some(asset) = self.mode_asset(&feed.id, symbol) else {
                    continue;
                };
                let plain = self.plain_bubble_asset(&feed.id, symbol).key;
                if plain != asset.key {
                    moved.push((asset.key, plain));
                }
            }
        }
        moved
    }
}
