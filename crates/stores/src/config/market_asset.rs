//! The asset a market is keyed by: an explicit declaration, never a guess at a
//! symbol's name.
use super::{AppConfig, FeedConfig, ProviderKind, key_matches};
use crate::StoreError;
use crate::symbols_file::AddedSymbols;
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

    /// The families the trading lock's state kept under `held` now trades as;
    /// none while the key stands. That key names no venue, so the feeds
    /// offering a symbol that `held` was the asset of, families aside, answer
    /// for it: another venue's look-alike stays itself. A contract no feed
    /// offers any more goes to every family declared for it.
    #[must_use]
    pub fn lock_families_of(&self, held: &str) -> BTreeSet<String> {
        let mut families = BTreeSet::new();
        let mut offered = false;
        for feed in &self.feeds {
            for symbol in &feed.symbols {
                if feed.plain_asset(symbol).key == held {
                    offered = true;
                    families.extend(feed.asset_family(symbol).cloned());
                }
            }
        }
        if !offered {
            families.extend(
                self.feeds
                    .iter()
                    .filter_map(|feed| feed.asset_family(held).cloned()),
            );
        }
        families.remove(held);
        families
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
