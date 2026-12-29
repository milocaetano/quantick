//! What an execution plugin says of its broker account, decided on without I/O
//! (`docs/plugins/PROTOCOL.md`, "Execution extension").
//!
//! **Contract:** [`machine`] decides everything and touches nothing: no clock,
//! socket or thread. [`link`] is the seam a connector fills.
//!
//! - **An unknown position is not zero**, and no entry goes out beside it.
//! - **Demo accounts only**, that net their positions.
//! - An order this application did not send is counted and never touched.
//!
//! It reads so far: nothing here can create an order.

// Panic hygiene, ahead of the workspace: crates/guards/src/panic_hygiene.rs.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod link;
pub mod machine;

pub use link::{ExecEvent, ExecLink};
pub use machine::{ExecSymbols, MappedSymbol, PluginCore, PluginVenueConfig};
