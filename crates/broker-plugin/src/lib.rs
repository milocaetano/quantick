//! A [`TradingVenue`](quantick_trading::TradingVenue) whose orders an execution
//! plugin carries to its broker (`docs/plugins/EXECUTION.md`, "Execution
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
//! - **Demo accounts only**, unless the grant says `allow_real_account`; either way the
//!   account nets its positions, and a contest or unread one takes no entry.
//! - An order this application did not send is counted and never touched here. But a
//!   flatten cancels it where the plugin declares `flatten_cancels: "all"`, so such
//!   a plugin gets exits only, the flatten among them.
//! - **One protective set at a time.** `machine/protect.rs` holds that rule: a stop is
//!   the position's only once the broker holds it, and nothing sends one again but a hand.
//!
//! **A flatten, end to end** (files under `src/`):
//!
//! 1. `venue.rs`: `PluginVenue::flatten` calls the core.
//! 2. `machine/exit.rs`: `press` lets it wait behind a fresh unfinished exit.
//! 3. `send_exit`, then `flatten_here`, find the account and contract shown.
//! 4. `send_flatten`, the only builder, draws the request number, tracks its row
//!    and queues `HostToPluginMsg::Flatten`.
//! 5. `venue.rs` hands the queue to [`ExecLink::send`]; in the app,
//!    `feed/src/plugin_venue/runner.rs` stores the number, then writes it.
//! 6. `machine.rs` takes `FlattenResult` to `on_flatten_result`, which says what
//!    may still be open.
//! 7. `finish_exits` ends it once no order of it can trade and a complete snapshot,
//!    asked for after that, states the position.
//!
//! The kill switch (`machine/halt.rs`) also ends in `send_flatten`.
//!
//! Still missing, on a real account as on a demo one, and refused in words: a stop or
//! target on a resting order, a stop entry, adding or removing one of a set that is there.
//! The core forgets a halt with its process; the route keeps it over a restart
//! (`paper/src/route/session/kept_halt.rs`).

// Panic hygiene, ahead of the workspace: crates/guards/src/panic_hygiene.rs.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod link;
pub mod machine;
pub mod venue;

pub use link::{ExecEvent, ExecLink};
pub use machine::{ExecSymbols, MappedSymbol, PluginCore, PluginVenueConfig};
pub use venue::PluginVenue;
