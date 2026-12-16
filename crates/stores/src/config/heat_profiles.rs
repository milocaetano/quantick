//! Heat profiles in the config: the ones it defines (`[heat_profiles.<name>]`,
//! band cuts and an optional ramp) and the one each asset reads in
//! (`symbol_heat_profiles`). A name the config picks per asset, never a
//! symbol or venue in code.

use std::collections::BTreeMap;

use crate::StoreError;
use quantick_orderflow::HeatProfile;
use quantick_orderflow::heat_profile::{BUILT_IN_HEAT_PROFILES, BandRanks};
use serde::{Deserialize, Deserializer};

use super::{AppConfig, FeedConfig, declared};

/// One profile as the config writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DefinedProfile {
    /// The share of the book's levels at or under each band's largest size,
    /// bands 1 to 15, rising.
    band_cuts: [f64; 15],
    /// Count a level once per price and size, so a blinking wall cannot
    /// move high cuts.
    #[serde(default)]
    once_per_level: bool,
    /// Rank a row grouping several levels among rows of as many levels, so
    /// a dense book reads as calm at a wide zoom as at native rows.
    #[serde(default)]
    rank_rows: bool,
    /// Nine `#RRGGBB` colours at the legacy ramp stops; absent, the
    /// palette's own ramp.
    #[serde(default)]
    ramp: Option<[String; 9]>,
}

fn rgb(colour: &str) -> Option<[u8; 3]> {
    let hex = colour.strip_prefix('#')?;
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// `[heat_profiles]`, each profile checked as it is read: rising cuts
/// inside the book, a ramp of nine colours, and no name a built-in holds.
pub(super) fn read_defined<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, HeatProfile>, D::Error> {
    use serde::de::Error as _;
    let defined = BTreeMap::<String, DefinedProfile>::deserialize(deserializer)?;
    let mut profiles = BTreeMap::new();
    for (name, profile) in defined {
        if HeatProfile::built_in(&name).is_some() {
            return Err(D::Error::custom(format!(
                "heat profile '{name}' is built in; define yours under another name"
            )));
        }
        let band_ranks = BandRanks::new(profile.band_cuts)
            .map_err(|error| D::Error::custom(format!("heat profile '{name}': {error}")))?;
        let ramp = match profile.ramp {
            None => None,
            Some(colours) => {
                let mut ramp = [[0; 3]; 9];
                for (slot, colour) in ramp.iter_mut().zip(&colours) {
                    *slot = rgb(colour).ok_or_else(|| {
                        D::Error::custom(format!(
                            "heat profile '{name}' has the ramp colour '{colour}', which is not \
                             #RRGGBB"
                        ))
                    })?;
                }
                Some(ramp)
            }
        };
        profiles.insert(
            name,
            HeatProfile {
                band_ranks,
                once_per_level: profile.once_per_level,
                rank_rows: profile.rank_rows,
                ramp,
            },
        );
    }
    Ok(profiles)
}

impl FeedConfig {
    /// The profile name this feed picks for `symbol`: the exact key, else
    /// the longest family pattern.
    #[must_use]
    pub fn declared_heat_profile(&self, symbol: &str) -> Option<&str> {
        declared(&self.symbol_heat_profiles, symbol).map(|(_, name)| name.as_str())
    }
}

impl AppConfig {
    /// The profile called `name`: one this config defines, else a built-in.
    #[must_use]
    pub fn named_heat_profile(&self, name: &str) -> Option<HeatProfile> {
        self.heat_profiles
            .get(name)
            .copied()
            .or_else(|| HeatProfile::built_in(name))
    }

    /// Every profile name an asset may pick, built-ins first.
    #[must_use]
    pub fn heat_profile_names(&self) -> Vec<&str> {
        BUILT_IN_HEAT_PROFILES
            .iter()
            .map(|(name, _)| *name)
            .chain(self.heat_profiles.keys().map(String::as_str))
            .collect()
    }

    /// The heat profile `symbol`'s book reads in, in a tab on `feed_id`:
    /// picked by the feed that offers the symbol (the tab's when it does,
    /// else the first that does, so a recording replayed elsewhere keeps its
    /// look), else the default.
    #[must_use]
    pub fn heat_profile(&self, feed_id: &str, symbol: &str) -> HeatProfile {
        let tab_feed = self.feed(feed_id);
        let offers = |feed: &&FeedConfig| feed.symbols.iter().any(|offered| offered == symbol);
        tab_feed
            .filter(offers)
            .or_else(|| self.feeds.iter().find(offers))
            .or(tab_feed)
            .and_then(|feed| feed.declared_heat_profile(symbol))
            .and_then(|name| self.named_heat_profile(name))
            .unwrap_or_default()
    }

    /// Each of `feed`'s picks names an offered symbol and a known profile.
    pub(super) fn validate_heat_profiles(&self, feed: &FeedConfig) -> Result<(), StoreError> {
        for (symbol, name) in &feed.symbol_heat_profiles {
            let id = &feed.id;
            if !feed
                .symbols
                .iter()
                .any(|offered| super::key_matches(symbol, offered))
            {
                return Err(StoreError::invalid(format!(
                    "feed '{id}' picks a heat profile for symbol '{symbol}', which matches \
                     none of the symbols it offers"
                )));
            }
            if self.named_heat_profile(name).is_none() {
                return Err(StoreError::invalid(format!(
                    "feed '{id}' picks the heat profile '{name}' for '{symbol}'; the profiles \
                     are {}",
                    self.heat_profile_names().join(", ")
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "heat_profiles_tests.rs"]
mod heat_profiles_tests;
