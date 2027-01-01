//! Which provider downloads a market: the one of a feed listing it, the
//! chart's first, else the chart's own. Built in or installed, whichever
//! manifest declares `[replay]`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use quantick_sources::config::PluginVenueSettings;
use quantick_sources::config::provider_manifest;

use crate::replay_download::{ManifestSource, NoSource, SessionSource};

/// A configured feed as a download sees it: its id, provider and symbols.
pub type Market<'a> = (&'a str, &'a str, &'a [String]);

/// The configured markets and the chart's feed.
#[derive(Default)]
pub struct Providers {
    markets: Vec<(String, String, Vec<String>)>,
    current: String,
    /// The hash a plugin's program must have, by plugin id.
    hashes: BTreeMap<String, String>,
    /// The listed symbols some provider downloads.
    served: BTreeSet<String>,
}

fn replays(provider: &str) -> bool {
    match crate::plugin::installed(provider) {
        Some((manifest, _)) => manifest.replay.is_some(),
        None => provider_manifest(provider).replay.is_some(),
    }
}

impl Providers {
    /// Take the configuration as it stands; nothing changes, nothing is copied.
    pub fn serve<'a>(
        &mut self,
        current: &str,
        markets: impl Iterator<Item = Market<'a>> + Clone,
        grants: &BTreeMap<String, PluginVenueSettings>,
    ) -> bool {
        let mut given = markets.clone();
        let held = self.markets.iter().all(|(feed, provider, symbols)| {
            given.next().is_some_and(|market| {
                market.0 == feed && market.1 == provider && market.2 == symbols.as_slice()
            })
        });
        if self.current == current && held && given.next().is_none() {
            return false;
        }
        self.current = current.to_owned();
        self.markets = markets
            .map(|(feed, provider, symbols)| {
                (feed.to_owned(), provider.to_owned(), symbols.to_vec())
            })
            .collect();
        self.hashes = (grants.iter())
            .filter_map(|(id, grant)| Some((id.clone(), grant.binary_sha256.clone()?)))
            .collect();
        let listed = self.markets.iter().flat_map(|(_, _, symbols)| symbols);
        self.served = listed
            .filter(|symbol| self.provider_for(symbol).is_some())
            .cloned()
            .collect();
        true
    }

    /// Whether nothing was served yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.markets.is_empty()
    }

    /// Whether some provider downloads the listed `symbol`.
    #[must_use]
    pub fn offers(&self, symbol: &str) -> bool {
        self.served.contains(symbol)
    }

    fn provider_for(&self, symbol: &str) -> Option<&str> {
        let lists =
            |market: &&(String, String, Vec<String>)| market.2.iter().any(|one| one == symbol);
        let chart = |market: &&(String, String, Vec<String>)| market.0 == self.current;
        let listed = self.markets.iter().any(|market| lists(&market));
        let first = self.markets.iter().filter(chart);
        first
            .chain(self.markets.iter().filter(|market| !chart(market)))
            .filter(|market| if listed { lists(market) } else { chart(market) })
            .map(|(_, provider, _)| provider.as_str())
            .find(|provider| replays(provider))
    }

    /// What downloads `symbol`. `shelf` is the data folder a built-in
    /// provider's command is told.
    #[must_use]
    pub fn source(&self, symbol: &str, shelf: Option<&Path>) -> Box<dyn SessionSource> {
        let Some(provider) = self.provider_for(symbol) else {
            return Box::new(NoSource);
        };
        match crate::plugin::installed(provider) {
            Some((manifest, folder)) => {
                let hash = self.hashes.get(&manifest.id).cloned();
                Box::new(ManifestSource::installed(manifest, folder, hash))
            }
            None => Box::new(ManifestSource::new(provider_manifest(provider), shelf)),
        }
    }
}
