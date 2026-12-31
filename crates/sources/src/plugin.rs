//! The provider plugin contract as the core reads it: the wire types of
//! `quantick-plugin-protocol`, mapped onto [`FeedCapabilities`].

pub use quantick_plugin_protocol::*;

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

#[cfg(test)]
#[path = "plugin_tests.rs"]
mod plugin_tests;
