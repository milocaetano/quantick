//! The asset a market is keyed by: an explicit declaration, never a guess at a
//! symbol's name.
use super::{AppConfig, FeedConfig, ProviderKind, key_matches};
use crate::StoreError;
use crate::symbols_file::AddedSymbols;
use quantick_sources::config::{MapRefusal, VenueGrant};
use quantick_workspace::market_list::{CatalogMarket, Venue, VenueKind};
use std::collections::BTreeSet;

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
        (self.family_on(venue, symbol).cloned())
            .unwrap_or_else(|| self.asset_without_family(venue, symbol))
    }

    fn family_on(&self, venue: &str, symbol: &str) -> Option<&String> {
        match self.feed(venue) {
            Some(feed) => feed.asset_family(symbol),
            None => (self.feeds.iter())
                .filter_map(|feed| feed.asset_family(symbol))
                .max_by_key(|family| family.len()),
        }
    }

    /// What [`Self::market_asset`] answers where no family is declared.
    fn asset_without_family(&self, venue: &str, symbol: &str) -> String {
        match self.feed(venue) {
            Some(feed) => feed.plain_asset(symbol).key,
            None => self.plain_bubble_asset(venue, symbol).key,
        }
    }

    /// The families a market kept under `held` on `venue` is part of now: the
    /// one declared for `held` itself, offered still or not, and those of the
    /// symbols it was the asset of before. None while the key stands.
    #[must_use]
    pub fn market_families_of(&self, venue: &str, held: &str) -> BTreeSet<String> {
        let feeds =
            (self.feeds.iter()).filter(|feed| self.feed(venue).is_none_or(|own| own.id == feed.id));
        let mut families: BTreeSet<String> = feeds
            .flat_map(|feed| &feed.symbols)
            .filter(|symbol| self.asset_without_family(venue, symbol) == held)
            .map(String::as_str)
            .chain([held])
            .filter_map(|symbol| self.family_on(venue, symbol).cloned())
            .collect();
        families.remove(held);
        families
    }

    /// Why the enabled execution plugin takes no order for `chart_symbol` on
    /// feed `feed_id`, as the sentence its route shows: the map would trade
    /// another asset than the chart shows, or split one contract's daily loss
    /// limit in two, since the trading lock keeps it by route and
    /// [asset](Self::market_asset). `None` when nothing blocks it, or no
    /// execution plugin is on. An entry's `until` day is
    /// [`SymbolMap::resolve`](quantick_sources::config::SymbolMap::resolve)'s.
    ///
    /// Only charts of one contract are compared: two contracts of a market
    /// whose feeds spell its family differently keep a limit each.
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
        for (chart, _) in entries().filter(|(_, other)| other.symbol == execution) {
            for feed in self.feeds.iter().filter(|feed| offers(feed, chart)) {
                let other = self.market_asset(&feed.id, chart);
                // A chart that reads its own pair as two assets is blocked
                // itself, so it can open no second ledger.
                if other != asset && other == self.market_asset(&feed.id, execution) {
                    return Some(format!(
                        "{table} trades '{execution}' for '{chart_symbol}' as asset '{asset}' on \
                         feed '{feed_id}', but as '{other}' on feed '{}'; declare the same \
                         asset_families entry on both, or each keeps its own daily loss limit",
                        feed.id
                    ));
                }
            }
        }
        None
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
