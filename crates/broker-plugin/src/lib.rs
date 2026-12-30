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
//! - **One exit at a time.** `machine/exit.rs` holds that rule. No gate of an entry
//!   stops one, and nothing repeats one.
//! - **Demo accounts only**, that net their positions.
//! - An order this application did not send is counted and never touched here. But a
//!   flatten cancels it where the plugin declares `flatten_cancels: "all"`, so such
//!   a plugin gets exits only, the flatten among them.
//! - **One protective set at a time.** `machine/protect.rs` holds that rule: a stop is
//!   the position's only once the broker holds it, and nothing sends one again but a hand.
//!
//! Not here yet, and refused in words: a stop or target on a resting order, moving one
//! that is set, amends. No route may offer it for a real account until they are.

// Panic hygiene, ahead of the workspace: crates/guards/src/panic_hygiene.rs.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod link;
pub mod machine;
pub mod venue;

pub use link::{ExecEvent, ExecLink};
pub use machine::{ExecSymbols, MappedSymbol, PluginCore, PluginVenueConfig};
pub use venue::PluginVenue;
