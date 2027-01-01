//! quantick-paper — the paper account, headless.
//!
//! The deciding half of paper trading: the account that places, fills, protects,
//! sizes and journals ([`account`]), the desk in front of it ([`desk`]), and the
//! report read back from the journal ([`report`]). One account, so a fill rule or a
//! journal byte cannot differ between the consumers that reach it; headless.

pub mod account;
pub mod desk;
pub mod error;
pub mod format;
pub mod home;
pub mod instruments;
pub mod kept_day;
mod leg;
pub mod order_gate;
pub mod order_strategies;
pub mod pnl;
pub mod rates;
pub mod report;
pub mod risk_sizing;
pub mod route;
pub mod state;
pub mod trading_lock;

#[cfg(any(test, feature = "test-support"))]
pub mod fake_broker;
#[cfg(any(test, feature = "test-support"))]
pub mod two_charts;

pub use account::PaperAccount;
pub use error::PaperError;
pub use quantick_plugin_api as plugin_api;
pub use quantick_trading::{
    BracketTarget, ClosedTrade, EntryKind, ExitPart, InstrumentMoney, OrderRole, POSITION_UNKNOWN,
    Position, Positions,
};

#[cfg(test)]
#[path = "lib_tests.rs"]
mod scratch;
