//! Hyperliquid perpetual market data for quantick, over the provider plugin
//! protocol: public trades, the venue's 20-level book, its candles and the
//! day's open. No account and no orders.
//!
//! Hyperliquid's `tid` is a 50-bit hash and is not monotonic, so repeats are
//! dropped by `(block time, tid)` ([`wire`]) and a reconnect that does not reach
//! a print already held is marked as a gap of unknown size.

pub mod book;
pub mod bridge;
pub mod candles;
pub mod day;
pub mod depth;
pub mod history;
pub mod stream;
pub mod symbols;
pub mod wire;

pub use bridge::{Options, STARTUP_RECOVERY_TIMEOUT, run};

/// The venue's spelling of `symbol`: capitals, except its thousand-coins
/// (`kPEPE`), whose `k` stays small.
#[must_use]
pub fn coin(symbol: &str) -> String {
    let thousands = symbol
        .strip_prefix('k')
        .is_some_and(|rest| !rest.is_empty() && !rest.chars().any(char::is_lowercase));
    if thousands {
        symbol.to_owned()
    } else {
        symbol.to_uppercase()
    }
}
use quantick_plugin_kit::connect;
pub use quantick_plugin_kit::{backoff, plan};
use quantick_plugin_protocol::PluginCapabilitiesWire;

pub const PLUGIN_ID: &str = "hyperliquid";
pub const PLUGIN_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Hyperliquid mainnet WebSocket endpoint.
pub const HYPERLIQUID_WS_URL: &str = "wss://api.hyperliquid.xyz/ws";

/// What the venue gives, said in `hello` and in `plugin.toml`.
pub const CAPABILITIES: PluginCapabilitiesWire = PluginCapabilitiesWire {
    book_capture: true,
    history_paging: false,
    traded_volume: true,
    deal_counter: false,
    ohlcv_history: true,
    ohlcv_aggressor_split: false,
    native_candle_intervals: true,
    order_routing: false,
    history_retention_reached: false,
};
