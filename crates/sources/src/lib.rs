//! What a market-data source is, below the host that runs one.
//!
//! [`config`] is the feed-shaped half of the cockpit's configuration: which
//! backend streams a feed, what it can report, how the MetaTrader listener is
//! addressed. [`history_reach`] is how far one press of *load older* reaches,
//! as a campaign told what the chart holds. [`recovery`] names the two ways
//! an operator revives a stalled feed, [`stall`] when a feed has stopped
//! making progress, [`notice_report`] what the popup reports about it,
//! [`reconnect`] when a venue websocket retries, and [`sync`] why new entries
//! pause while the chart is out of sync with it. [`ohlcv`], [`candles`] and
//! [`candle_base`] are the venue-candle vocabulary: the bases a chart folds
//! from, the folds themselves, and which base a chart is after. [`feed_event`]
//! is what a feed says to the chart it serves, [`link_request`] what a tab
//! asks of its feed, and [`seams`] where its tape
//! resumes and which silences it marks. [`drain_time`] is how long a tab's
//! drains took, over its newest live prints. All are headless — no runtime,
//! no thread, no clock — so the config document in `quantick-stores` and the
//! feed host in `quantick-feed` share them without the first linking the
//! second's network stack.

// Panic hygiene, ahead of the workspace: crates/guards/src/panic_hygiene.rs.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod candle_base;
pub mod candle_series;
pub mod candles;
pub mod config;
pub mod day_reference;
pub mod drain_time;
pub mod error;
pub mod feed_event;
pub mod history_reach;
pub mod history_run;
pub mod link_port;
pub mod link_request;
pub mod notice_report;
pub mod ohlcv;
pub mod perpetual;
pub mod plugin;
pub mod plugin_catalog;
pub mod reconnect;
pub mod recovery;
pub mod seams;
pub mod stall;
pub mod sync;
pub mod timing;
pub mod trade_admission;
