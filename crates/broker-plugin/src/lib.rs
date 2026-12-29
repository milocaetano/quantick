//! A [`TradingVenue`](quantick_trading::TradingVenue) whose orders an execution
//! plugin carries to its broker (`docs/plugins/PROTOCOL.md`, "Execution
//! extension").
//!
//! **Contract:** [`machine`] decides everything and touches nothing: no clock,
//! socket or thread. [`link`] is the seam a connector fills, and [`PluginVenue`]
//! joins the two behind the trading ports.
//!
//! - **An order is sent once.** One function creates orders, each under an id of
//!   its own; no timer, reconnect, snapshot or error sends one again.
//! - **An order that may be live is never forgotten.** `machine/orders.rs` holds
//!   that rule, whole.
//! - **An unknown position is not zero.** Nothing is sized from it, and no entry
//!   goes out beside it.
//! - **Demo accounts only**, that net their positions.
//! - An order this application did not send is counted and never touched.
//!
//! Not here yet, and refused in words: close, flatten, stops, targets, amends.
//! So nothing may link this crate until they are.

// Panic hygiene, ahead of the workspace: crates/guards/src/panic_hygiene.rs.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod link;
pub mod machine;
pub mod venue;

pub use link::{ExecEvent, ExecLink};
pub use machine::{ExecSymbols, MappedSymbol, PluginCore, PluginVenueConfig};
pub use venue::PluginVenue;
