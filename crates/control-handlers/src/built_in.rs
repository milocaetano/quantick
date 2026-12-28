//! The plugins built into quantick, a line each. The top bar, the Discipline
//! window and `plugin.list` read them here.

use quantick_paper::plugin_api::plugin::Plugin;

pub use quantick_trading_lock::PLUGIN as TRADING_LOCK;

pub const PLUGINS: &[Plugin] = &[TRADING_LOCK, quantick_trade_notes::PLUGIN];
