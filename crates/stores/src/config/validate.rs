//! Whole-config validation: ids, defaults, symbols, sections and the MetaTrader port map.

use std::collections::BTreeMap;

use quantick_sources::config::VenueGrant;
use quantick_sources::plugin::validate_plugin_id;

use super::{AppConfig, ProviderKind, key_matches};
use crate::StoreError;

impl AppConfig {
    fn metatrader_feeds_offering(&self, symbol: &str) -> Vec<&str> {
        self.feeds
            .iter()
            .filter(|feed| {
                feed.provider == ProviderKind::MetaTrader
                    && feed.symbols.iter().any(|offered| offered == symbol)
            })
            .map(|feed| feed.id.as_str())
            .collect()
    }

    /// Refuse a MetaTrader port map that would misbehave silently: a key no MetaTrader
    /// feed offers (it would fall back to the shared port), or a symbol two MetaTrader
    /// feeds both offer (both would share one listener).
    fn validate_ports_against_catalog(&self) -> Result<(), StoreError> {
        for symbol in self.metatrader.ports.keys() {
            match self.metatrader_feeds_offering(symbol).as_slice() {
                [] => {
                    return Err(StoreError::invalid(format!(
                        "[metatrader.ports] maps '{symbol}', which no metatrader feed offers; \
                         it would silently fall back to the shared listen_addr port"
                    )));
                }
                [_] => {}
                [first, rest @ ..] => {
                    return Err(StoreError::invalid(format!(
                        "[metatrader.ports] maps '{symbol}', which is offered by {} metatrader \
                         feeds ('{first}' and '{}'); one port cannot carry both",
                        rest.len() + 1,
                        rest.join("', '")
                    )));
                }
            }
        }
        Ok(())
    }

    /// Refuse a symbol map that would trade another asset than the chart shows,
    /// or split one contract's daily loss limit in two: the trading lock keeps
    /// it by route and [asset](Self::market_asset). The map does not say which
    /// feed a chart is on, so every feed offering its symbol must agree.
    fn validate_execution_assets(&self) -> Result<(), StoreError> {
        let Some(VenueGrant::Plugin(id)) = self.broker.enabled_venue() else {
            return Ok(());
        };
        let table = format!("broker.plugins.{id}.symbols");
        let mut contracts: BTreeMap<&str, (String, &str)> = BTreeMap::new();
        let entries = self.broker.plugins.get(&id).into_iter();
        for (chart, mapped) in entries.flat_map(|plugin| plugin.symbols.iter()) {
            let execution = mapped.symbol.as_str();
            let mut offered = false;
            for feed in &self.feeds {
                if !feed.symbols.iter().any(|symbol| symbol == chart) {
                    continue;
                }
                offered = true;
                let asset = self.market_asset(&feed.id, chart);
                let traded = self.market_asset(&feed.id, execution);
                if asset != traded {
                    return Err(StoreError::invalid(format!(
                        "{table} maps '{chart}' to '{execution}', but feed '{}' reads them as \
                         two assets, '{asset}' and '{traded}'; if they are one market, add a \
                         family matching both to its asset_families",
                        feed.id
                    )));
                }
                let (first, first_feed) = contracts
                    .entry(execution)
                    .or_insert_with(|| (asset.clone(), feed.id.as_str()));
                if *first != asset {
                    return Err(StoreError::invalid(format!(
                        "{table} trades '{execution}' for '{chart}' as asset '{asset}' on feed \
                         '{}', but as '{first}' on feed '{first_feed}'; declare the same \
                         asset_families entry on both, or each keeps its own daily loss limit",
                        feed.id
                    )));
                }
            }
            if !offered {
                return Err(StoreError::invalid(format!(
                    "{table} maps '{chart}' to '{execution}', but no [[feeds]] entry offers \
                     '{chart}', so nothing says they are one asset"
                )));
            }
        }
        Ok(())
    }

    /// Validate internal consistency: feeds present, unique ids, valid symbols, a
    /// default selection that resolves, and a collision-free MetaTrader port map.
    ///
    /// # Errors
    ///
    /// Returns a human-readable message describing the first problem found.
    pub fn validate(&self) -> Result<(), StoreError> {
        self.metatrader.validate()?;
        self.broker.validate(&self.metatrader)?;
        for plugin_id in self.broker.plugins.keys() {
            validate_plugin_id(plugin_id).map_err(|reason| {
                StoreError::invalid(format!("[broker.plugins] has an invalid key: {reason}"))
            })?;
        }
        self.paper.validate()?;
        self.history.validate()?;
        if self.feeds.is_empty() {
            return Err(StoreError::invalid(
                "no feeds configured; add at least one [[feeds]] entry",
            ));
        }
        for (i, feed) in self.feeds.iter().enumerate() {
            if feed.id.trim().is_empty() {
                return Err(StoreError::invalid(format!("feed #{i} has an empty id")));
            }
            match (feed.provider, feed.plugin_id.as_deref()) {
                (ProviderKind::Plugin, Some(plugin_id)) => {
                    validate_plugin_id(plugin_id).map_err(|reason| {
                        StoreError::invalid(format!(
                            "feed '{}' has invalid plugin_id: {reason}",
                            feed.id
                        ))
                    })?;
                }
                (ProviderKind::Plugin, None) => {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' uses provider = \"plugin\" and must set plugin_id",
                        feed.id
                    )));
                }
                (_, Some(_)) => {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' sets plugin_id, which is only valid when provider = \"plugin\"",
                        feed.id
                    )));
                }
                (_, None) => {}
            }
            if feed.symbols.is_empty() {
                return Err(StoreError::invalid(format!(
                    "feed '{}' lists no symbols",
                    feed.id
                )));
            }
            // Symbols match the venue's names exactly, so padding is a silent mismatch.
            for symbol in &feed.symbols {
                if !feed.provider.canonical_symbol(symbol) {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' requires {}",
                        feed.id,
                        feed.provider.symbol_grammar()
                    )));
                }
                if symbol.trim().is_empty() {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' lists an empty symbol",
                        feed.id
                    )));
                }
                if symbol.trim() != symbol {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' lists symbol '{symbol}' with surrounding whitespace; \
                         a venue matches its instrument names exactly",
                        feed.id
                    )));
                }
            }
            if self.feeds.iter().filter(|f| f.id == feed.id).count() > 1 {
                return Err(StoreError::invalid(format!(
                    "duplicate feed id '{}'",
                    feed.id
                )));
            }
            // Whether the name resolves is the presets file's business.
            if feed
                .bubble_preset
                .as_ref()
                .is_some_and(|name| name.trim().is_empty())
            {
                return Err(StoreError::invalid(format!(
                    "feed '{}' names an empty bubble_preset",
                    feed.id
                )));
            }
            feed.validate_asset_modes()?;
            feed.validate_asset_aliases()?;
            feed.validate_contract_rolls()?;
            feed.validate_widgets()?;
            feed.validate_costs()?;
            feed.validate_icons()?;
            self.validate_heat_profiles(feed)?;
            feed.sync.validate(&feed.id)?;
            let idle_range = 1..=quantick_sources::reconnect::MAX_IDLE_TIMEOUT_SECS;
            if !idle_range.contains(&feed.idle_timeout_secs) {
                return Err(StoreError::invalid(format!(
                    "feed '{}' sets idle_timeout_secs to {} - it must be 1 to {}",
                    feed.id,
                    feed.idle_timeout_secs,
                    idle_range.end()
                )));
            }
            for (symbol, preset) in &feed.symbol_bubble_presets {
                if !feed
                    .symbols
                    .iter()
                    .any(|offered| key_matches(symbol, offered))
                {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' maps a bubble preset for symbol '{symbol}', which matches \
                         none of the symbols it offers",
                        feed.id
                    )));
                }
                if preset.trim().is_empty() {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' names an empty bubble preset for symbol '{symbol}'",
                        feed.id
                    )));
                }
            }
            // An opening spec must be one the live controls could produce.
            if let Some(bars) = &feed.default_bars {
                let spec = quantick_engine::bar_registry::BUILTIN_BARS
                    .parse(bars)
                    .map_err(|message| {
                        StoreError::invalid(format!(
                            "feed '{}' has an invalid default_bars: {message}",
                            feed.id
                        ))
                    })?;
                // A deal bar needs a deal counter only some providers carry.
                if spec.kind().needs_deal_counter() && !feed.provider.may_count_deals() {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' opens on '{bars}', but trades bars need a deal counter and \
                         only MetaTrader feeds carry one",
                        feed.id
                    )));
                }
            }
            if feed.record_deals && !feed.provider.may_count_deals() {
                return Err(StoreError::invalid(format!(
                    "feed '{}' sets record_deals, but only MetaTrader feeds carry a deal \
                     counter to record",
                    feed.id
                )));
            }
        }
        // Needs the catalog validated first.
        self.validate_ports_against_catalog()?;
        self.validate_execution_assets()?;
        let Some(default) = self.feed(&self.default_feed) else {
            return Err(StoreError::invalid(format!(
                "default_feed '{}' is not among the configured feeds",
                self.default_feed
            )));
        };
        if !default.symbols.contains(&self.default_symbol) {
            return Err(StoreError::invalid(format!(
                "default_symbol '{}' is not offered by feed '{}'",
                self.default_symbol, self.default_feed
            )));
        }
        Ok(())
    }
}
