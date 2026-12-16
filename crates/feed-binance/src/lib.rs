//! quantick-feed-binance — live aggTrades feed from Binance public endpoints.
//!
//! Produces the trade stream that `quantick-engine` consumes. Requires no API
//! key: Binance market-data endpoints are public.
//!
//! The [`wire`] module is the pure, deterministic translation layer from
//! Binance's aggTrade JSON to the engine's [`quantick_engine::Trade`]. The
//! [`backfill`] module fetches recent history over REST so the chart opens
//! populated. The live WebSocket stream and reconnect handling build on top in
//! later milestones.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable
    )
)]

mod invariant;

pub mod backfill;
pub mod continuity;
pub mod depth;
pub mod klines;
pub mod market;
pub mod reconnect;
pub mod stream;
pub mod wire;

pub use backfill::{
    AggTradeSource, BackfillBatch, BinanceHttp, FeedError, backfill, backfill_before,
    backfill_before_with_boundary, backfill_with_boundary,
};
pub use continuity::{Anomaly, ContinuityTracker};
pub use klines::{
    BinanceKlineHttp, KLINE_INTERVAL_1D, KLINE_INTERVAL_1M, Kline, KlineHistory, KlineSource,
    ONE_MINUTE_MS, fetch_history, kline_interval_for,
};
pub use market::BinanceMarket;
pub use reconnect::run_with_reconnect;
pub use stream::{BINANCE_WS_BASE, agg_trade_url, run_agg_trade_stream};
