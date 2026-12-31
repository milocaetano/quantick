//! The provider plugin contract as the core reads it: the wire types of
//! `quantick-plugin-protocol`, mapped onto [`FeedCapabilities`].

pub use quantick_plugin_protocol::*;

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::config::{FeedCapabilities, HistoryBoundary};

impl From<PluginCapabilitiesWire> for FeedCapabilities {
    fn from(wire: PluginCapabilitiesWire) -> Self {
        Self {
            transport: true,
            book_capture: wire.book_capture,
            history_paging: wire.history_paging && !wire.history_retention_reached,
            history_boundary: wire
                .history_retention_reached
                .then_some(HistoryBoundary::VenueRetention),
            traded_volume: wire.traded_volume,
            deal_counter: wire.deal_counter,
            ohlcv_history: wire.ohlcv_history,
            ohlcv_generation: 0,
            ohlcv_daily_generation: 0,
            ohlcv_aggressor_split: wire.ohlcv_aggressor_split,
            native_candle_intervals: wire.native_candle_intervals,
            order_routing: wire.order_routing,
        }
    }
}

/// Every id an installed plugin that is off answers for, with the name the
/// plugin list shows: the config load notes it, the feed host says it.
static OFF: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// Replace the noted names with those of `off`.
pub fn note_off_plugins<'a>(off: impl Iterator<Item = &'a PluginManifest>) {
    let names = off.flat_map(|manifest| {
        let feeds = manifest.feeds.iter().map(|feed| &feed.id);
        let ids = std::iter::once(&manifest.id).chain(feeds);
        ids.map(|id| (id.clone(), manifest.name.clone()))
    });
    *OFF.lock().unwrap_or_else(PoisonError::into_inner) = names.collect();
}

/// The name of the installed plugin that is off and answers `id`.
#[must_use]
pub fn off_plugin_name(id: &str) -> Option<String> {
    let names = OFF.lock().unwrap_or_else(PoisonError::into_inner);
    names.get(id).cloned()
}

#[cfg(test)]
#[path = "plugin_tests.rs"]
mod plugin_tests;
