//! Binance market data for quantick over the provider plugin protocol: Spot
//! and USD-M perpetual trades, synchronized books, candles and the day's open.
//! Public data only: no account and no orders.
//!
//! Trades carry the venue's aggregate id, sequential per symbol, so repeats
//! are dropped and holes are counted ([`continuity`]). Both markets are served
//! by one process; a symbol ending in `.p` is a perpetual ([`market`]).

pub mod admission;
pub mod backfill;
pub mod book_feed;
pub mod bridge;
pub mod continuity;
pub mod day;
pub mod depth;
pub mod history;
pub mod klines;
pub mod market;
pub mod outbound;
mod quiet;
pub mod reconnect;
pub mod reference;
pub mod replay;
pub mod stream;
pub mod symbols;
pub mod tape;
pub mod wire;

pub use bridge::{Options, Venue, run};
pub use market::BinanceMarket;
use quantick_plugin_kit::connect;
pub use quantick_plugin_kit::{backoff, plan};
use quantick_plugin_protocol::PluginCapabilitiesWire;

pub const PLUGIN_ID: &str = "binance";
pub const PLUGIN_VERSION: &str = env!("CARGO_PKG_VERSION");

/// What the venue gives, said in `hello` and in `plugin.toml`.
pub const CAPABILITIES: PluginCapabilitiesWire = PluginCapabilitiesWire {
    book_capture: true,
    history_paging: true,
    traded_volume: true,
    deal_counter: false,
    ohlcv_history: true,
    ohlcv_aggressor_split: true,
    native_candle_intervals: true,
    order_routing: false,
    history_retention_reached: false,
};
