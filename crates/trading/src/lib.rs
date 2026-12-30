//! The venue-neutral trading vocabulary, and the port every execution
//! backend implements.
//!
//! This crate answers one question: *what does a surface need to know about
//! execution before it knows which venue is executing?* Orders, brackets,
//! positions, fills, round trips and refusals are all facts about trading,
//! not about simulation — so they live here, and the deterministic paper
//! simulator in `quantick-sim` is one implementation of [`TradingVenue`]
//! rather than the definition of the domain. A real broker adapter docks at
//! the same trait without the chart, the ticket or the control plane
//! learning a second vocabulary.
//!
//! # Where the line is drawn
//!
//! The port covers the **order lifecycle**: submitting intents, amending
//! prices and brackets, cancelling, closing, and reading back what is
//! working and what is open. It deliberately stops short of two things that
//! belong to a *practice* venue rather than to venues in general — the
//! `quantick-trades` CSV journal and the performance report, both of which
//! stay in `quantick-sim`. A broker reports its own history; re-deriving it
//! from a simulated round trip would be the wrong kind of reuse.
//!
//! # A pure domain crate
//!
//! Like `engine`: no UI, no network, no async, no wall clock, no randomness.
//! Every timestamp in here is the venue time of a trade someone was shown.
//! It depends on `engine` for [`Side`](quantick_engine::Side) and
//! [`Trade`](quantick_engine::Trade) and the civil day a stored rate belongs
//! to, and on nothing else in the workspace.

// Panic hygiene, ahead of the workspace: crates/guards/src/panic_hygiene.rs.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod broker;
mod command;
mod costs;
pub mod doubt;
mod drawdown;
mod events;
mod fill;
mod intent;
mod money;
mod order;
mod origin;
mod position;
mod positions;
pub mod rates;
pub mod reconcile;
mod venue;
mod wire;

#[cfg(any(test, feature = "fake"))]
pub mod conduct;
#[cfg(any(test, feature = "fake"))]
pub mod fake;

pub use broker::{
    AccountFacts, BrokerConnector, BrokerVenue, LinkState, MarginMode, ModesRead, TradeMode,
};
pub use command::Command;
pub use costs::{Commission, CostsError, FillCosts};
pub use drawdown::deepest_drawdown;
pub use events::{
    CancelReason, FLATTEN_AGAIN, RejectReason, VENUE_TEXT_BYTES, VenueEvent, VenueNotice,
    VenueRequest, VenueText,
};
pub use fill::{ExitReason, Fill, FillRole};
pub use intent::{BracketTarget, CloseAmount, OrderIntent};
pub use money::{
    Currency, InstrumentMoney, Money, MoneySource, SizeOutcome, SizeRefusal, SizedEntry, risk_at,
    size_for_risk, stop_distance_per_unit,
};
pub use order::{
    Bracket, EntryKind, ExitPart, LadderError, MAX_EXIT_PARTS, OcoId, Order, OrderId, OrderRole,
};
pub use origin::TradeOrigin;
pub use position::{Book, ClosedTrade, Position, signed_points};
pub use positions::{ClosedPosition, Positions, Tally};
pub use venue::{POSITION_UNKNOWN, TradingVenue};
pub use wire::{ActionEntryKind, ActionSide};
