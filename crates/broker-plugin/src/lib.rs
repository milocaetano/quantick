//! A [`TradingVenue`](quantick_trading::TradingVenue) whose orders an
//! execution plugin carries to its broker (`docs/plugins/PROTOCOL.md`,
//! "Execution extension").
//!
//! [`machine`] decides everything and touches nothing: no clock, socket or
//! thread, so a test scripts every plugin ([`fake::FakePlugin`]). [`link`] is
//! the seam its connector fills, and [`PluginVenue`] joins the two behind the
//! port. Every safety rule sits here, so no plugin can weaken one.
//!
//! # What this venue will not do
//!
//! - **Send an order twice.** Each id leaves once; no timer, reconnect,
//!   snapshot or error path sends it again. One without an answer is unknown
//!   and blocks entries until the plugin names it or the trader acknowledges it.
//! - **Hold an exit back.** Cancel, close and flatten ask only whether the
//!   plugin can be reached. A close that cannot be sized safely says so and
//!   leaves the flatten.
//! - **Reverse a position.** A close never exceeds what is open less what is
//!   already closing, and a flatten is offered again only once a fresh snapshot
//!   shows the position open with nothing closing it.
//! - **Touch what it did not place**, or trade an account that hedges.
//! - **Carry protection.** A stop or target is refused in words, not emulated.

// Panic hygiene, ahead of the workspace: crates/guards/src/panic_hygiene.rs.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod fake;
pub mod link;
pub mod machine;
pub mod venue;

pub use link::{ExecEvent, ExecLink};
pub use machine::{ExecSymbols, MappedSymbol, PluginCore, PluginVenueConfig};
pub use venue::PluginVenue;
