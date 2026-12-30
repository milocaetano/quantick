//! The asset a market is keyed by: an explicit declaration, never a guess at a
//! symbol's name.
use std::collections::BTreeMap;

use super::{AppConfig, FeedConfig, ProviderKind, declared, key_matches};
use crate::StoreError;
use crate::symbols_file::AddedSymbols;
use quantick_sources::config::{MapRefusal, VenueGrant};
use quantick_workspace::market_list::{CatalogMarket, Venue, VenueKind};

impl FeedConfig {
    fn asset_family(&self, symbol: &str) -> Option<&String> {
        self.asset_families
            .iter()
            .filter(|family| key_matches(family, symbol))
            .max_by_key(|family| family.len())
    }

    /// Every alias a key matching `symbol` declares, in key order.
    #[must_use]
    pub fn asset_aliases_of(&self, symbol: &str) -> Vec<String> {
        self.asset_aliases
            .iter()
            .filter(|(key, _)| key_matches(key, symbol))
            .flat_map(|(_, aliases)| aliases.iter().cloned())
            .collect()
    }

    pub(super) fn validate_asset_aliases(&self) -> Result<(), StoreError> {
        for (key, aliases) in &self.asset_aliases {
            if !self.symbols.iter().any(|offered| key_matches(key, offered)) {
                return Err(StoreError::invalid(format!(
                    "feed '{}' names aliases for '{key}', which matches none of the symbols it \
                     offers",
                    self.id
                )));
            }
            if aliases.iter().any(|alias| alias.trim().is_empty()) {
                return Err(StoreError::invalid(format!(
                    "feed '{}' names an empty alias for '{key}'",
                    self.id
                )));
            }
        }
        Ok(())
    }
}

impl AppConfig {
    /// The asset `symbol` belongs to on `venue`, stable across contract rolls: a real
    /// venue answers for itself (declared family, else its bubble key, else the
    /// symbol). A venue with no feed (a recording) takes any feed's family. Modes are
    /// left out: the venue is already the other half of a market's key.
    #[must_use]
    pub fn market_asset(&self, venue: &str, symbol: &str) -> String {
        if let Some(feed) = self.feed(venue) {
            return feed
                .asset_family(symbol)
                .cloned()
                .unwrap_or_else(|| feed.plain_asset(symbol).key);
        }
        self.feeds
            .iter()
            .filter_map(|feed| feed.asset_family(symbol))
            .max_by_key(|family| family.len())
            .cloned()
            .unwrap_or_else(|| self.plain_bubble_asset(venue, symbol).key)
    }

    /// Each asset name a family took over: the families, and whether a feed's
    /// symbol still goes by that name. Only a feed that offers the symbol says
    /// so: a name no feed lists may be another venue's, whatever family its
    /// prefix matches.
    #[must_use]
    pub fn assets_moved(&self) -> BTreeMap<String, (Vec<String>, bool)> {
        let plain = |feed: &FeedConfig, symbol: &str| {
            declared(&feed.symbol_bubble_presets, symbol)
                .map_or_else(|| symbol.to_owned(), |(key, _)| key.clone())
        };
        let mut moved: BTreeMap<String, (Vec<String>, bool)> = BTreeMap::new();
        for feed in &self.feeds {
            for symbol in &feed.symbols {
                let Some(family) = feed.asset_family(symbol) else {
                    continue;
                };
                let name = plain(feed, symbol);
                if name != *family {
                    let families = &mut moved.entry(name).or_default().0;
                    if !families.contains(family) {
                        families.push(family.clone());
                    }
                }
            }
        }
        if moved.is_empty() {
            return moved;
        }
        for feed in &self.feeds {
            for symbol in &feed.symbols {
                let asset = match feed.asset_family(symbol) {
                    Some(family) => family.clone(),
                    None => plain(feed, symbol),
                };
                if let Some((_, still_used)) = moved.get_mut(&asset) {
                    *still_used = true;
                }
            }
        }
        moved
    }

    /// Why the enabled execution plugin takes no order for `chart_symbol` on
    /// feed `feed_id`, as the sentence its route shows: the map would trade
    /// another asset than the chart shows, or split one contract's daily loss
    /// limit in two, since the trading lock keeps it by route and
    /// [asset](Self::market_asset). `None` when nothing blocks it, or no
    /// execution plugin is on. An entry's `until` day is
    /// [`SymbolMap::resolve`](quantick_sources::config::SymbolMap::resolve)'s.
    ///
    /// No two permitted charts of one contract have different assets: each is
    /// held to a granted MetaTrader feed's, else to the first feed's in config
    /// order. Two contracts of a market whose feeds spell its family
    /// differently still keep a limit each.
    ///
    /// Read from [`Self::feeds`] as they stand on every call, so no edit of
    /// the list can leave an old answer behind.
    #[must_use]
    pub fn execution_block(&self, feed_id: &str, chart_symbol: &str) -> Option<String> {
        let Some(VenueGrant::Plugin(id)) = self.broker.enabled_venue() else {
            return None;
        };
        let map = self.broker.plugins.get(&id).map(|plugin| &plugin.symbols);
        let entries = || map.into_iter().flat_map(|map| map.iter());
        let Some((_, mapped)) = entries().find(|(chart, _)| *chart == chart_symbol) else {
            return Some(MapRefusal::Unmapped.sentence().to_owned());
        };
        let table = format!("broker.plugins.{id}.symbols");
        let execution = mapped.symbol.as_str();
        let offers = |feed: &FeedConfig, symbol: &str| feed.symbols.iter().any(|s| s == symbol);
        if !(self.feed(feed_id)).is_some_and(|feed| offers(feed, chart_symbol)) {
            return Some(format!(
                "{table} maps '{chart_symbol}' to '{execution}', but feed '{feed_id}' does not \
                 offer '{chart_symbol}', so nothing says they are one asset"
            ));
        }
        let asset = self.market_asset(feed_id, chart_symbol);
        let traded = self.market_asset(feed_id, execution);
        if asset != traded {
            return Some(format!(
                "{table} maps '{chart_symbol}' to '{execution}', but feed '{feed_id}' reads them \
                 as two assets, '{asset}' and '{traded}'; if they are one market, add a family \
                 matching both to its asset_families, in [[feeds]] or the plugin's plugin.toml"
            ));
        }
        // Every chart of the contract must be keyed as one reference feed
        // keys it: a granted MetaTrader terminal's, whose charts the map does
        // not govern, else the first feed in config order.
        let terminal = |feed: &&FeedConfig| {
            self.broker.metatrader.enabled && feed.provider == ProviderKind::MetaTrader
        };
        let keyed = |feed: &FeedConfig| {
            let by_terminal = terminal(&feed);
            feed.symbols.iter().find_map(|symbol| {
                let mapped =
                    entries().any(|(chart, other)| chart == symbol && other.symbol == execution);
                if !mapped && !(by_terminal && symbol == execution) {
                    return None;
                }
                let key = self.market_asset(&feed.id, symbol);
                // A chart that reads its own pair as two assets is blocked
                // itself, so it is no reference.
                (by_terminal || key == self.market_asset(&feed.id, execution))
                    .then(|| (feed.id.clone(), key))
            })
        };
        let terminals = self.feeds.iter().filter(terminal);
        let (reference, other) = terminals.chain(&self.feeds).find_map(keyed)?;
        (other != asset).then(|| {
            format!(
                "{table} trades '{execution}' for '{chart_symbol}' as asset '{asset}' on \
                 feed '{feed_id}', but as '{other}' on feed '{reference}'; declare the same \
                 asset_families entry on both, or each keeps its own daily loss limit"
            )
        })
    }

    /// The letter a venue's markets wear (B, H, 5, or a plugin's manifest chip / P).
    #[must_use]
    pub fn venue_chip(&self, feed_id: &str) -> char {
        match self.feed(feed_id) {
            Some(feed) => match feed.provider {
                ProviderKind::Binance | ProviderKind::BinanceFutures => 'B',
                ProviderKind::Hyperliquid => 'H',
                ProviderKind::MetaTrader => '5',
                ProviderKind::Plugin => feed.plugin_chip.unwrap_or('P'),
            },
            None => '?',
        }
    }

    /// The venues and markets "Open a market" lists, in config order.
    #[must_use]
    pub fn market_catalog(&self, added: &AddedSymbols) -> (Vec<Venue>, Vec<CatalogMarket>) {
        let venues = self
            .feeds
            .iter()
            .map(|feed| Venue {
                feed_id: feed.id.clone(),
                name: feed.name.clone(),
                chip: self.venue_chip(&feed.id),
                kind: if feed.provider.is_implemented() {
                    VenueKind::Live
                } else {
                    VenueKind::ComingSoon
                },
                // Only what the feed declares: a market with no bar of its own
                // takes the active tab's, as `adopt_tab` decides.
                bar: (self.startup_spec_for(&feed.id)).map(|spec| spec.to_config_string()),
                bridged: match feed.provider {
                    ProviderKind::MetaTrader => true,
                    ProviderKind::Plugin => feed.plugin_bridged.unwrap_or(true),
                    _ => false,
                },
            })
            .collect();
        let markets = self
            .feeds
            .iter()
            .flat_map(|feed| feed.symbols.iter().map(move |symbol| (feed, symbol)))
            .map(|(feed, symbol)| CatalogMarket {
                feed_id: feed.id.clone(),
                symbol: symbol.clone(),
                asset: self.market_asset(&feed.id, symbol),
                aliases: feed.asset_aliases_of(symbol),
                user_added: added.contains(&feed.id, symbol) && !feed.ships(symbol),
            })
            .collect();
        (venues, markets)
    }
}

#[cfg(test)]
#[path = "market_asset_tests.rs"]
mod market_asset_tests;
