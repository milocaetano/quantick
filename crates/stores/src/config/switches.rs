//! What a switched-off plugin takes out of the loaded config, so that it starts
//! nothing. It only takes away: no grant is ever turned on here.

use super::{AppConfig, FeedConfig, METATRADER};
use crate::plugins::PluginRegistry;

/// Said when the switches would leave the window no market to open.
const NO_MARKET_LEFT: &str = "Every market is switched off, so the feeds stay as the config has \
     them. No orders go through a plugin that is off.";

impl AppConfig {
    /// Leave out the execution grants and feeds of everything `registry` has
    /// switched off. `declared` counts the config's own leading feeds; answers
    /// how many of those stay, and what to tell the user.
    pub(super) fn apply_switches(
        &mut self,
        registry: &PluginRegistry,
        declared: usize,
    ) -> (usize, Option<&'static str>) {
        // The built-in one: an installed plugin of its name takes its place.
        let metatrader_off = (registry.built_in()).any(|(one, on)| !on && one.id == METATRADER);
        self.broker.metatrader.enabled &= !metatrader_off;
        for (id, grant) in &mut self.broker.plugins {
            grant.enabled &= registry.is_on(id);
        }

        // An installed plugin hides every built-in it answers for, off or on:
        // no feed stays on the built-in while its sibling is gone.
        let on = |provider: &str| {
            let installed = registry.installed().iter();
            let mut answering = installed
                .filter(|one| one.manifest.answers(provider))
                .peekable();
            let answered =
                answering.peek().is_none() || answering.any(|one| registry.is_on(&one.manifest.id));
            registry.is_on(provider) && answered
        };
        let stays = |feed: &&FeedConfig| on(&feed.provider);
        let mut staying = self.feeds.iter().filter(stays);
        let Some(fallback) = staying.find(|feed| !feed.symbols.is_empty()) else {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "PLUGIN_SWITCHES_LEAVE_NO_MARKET",
                action = "keep_the_feeds",
                "every feed belongs to a plugin switched off"
            );
            return (declared, Some(NO_MARKET_LEFT));
        };
        let fallback = (fallback.id.clone(), fallback.symbols[0].clone());
        let kept = self.feeds.iter().take(declared).filter(stays).count();
        self.feeds.retain(|feed| on(&feed.provider));
        // A port for a symbol no MetaTrader feed offers fails validation.
        if metatrader_off {
            self.metatrader.ports.clear();
        }
        if self.feed(&self.default_feed).is_none() {
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "DEFAULT_FEED_SWITCHED_OFF",
                feed = %self.default_feed,
                fallback = %fallback.0,
                action = "open_the_first_feed_left",
                "the default feed belongs to a plugin switched off"
            );
            (self.default_feed, self.default_symbol) = fallback;
        }
        (kept, None)
    }
}

#[cfg(test)]
#[path = "switches_tests.rs"]
mod tests;
