//! The headless host machinery of the Quantick control plane.
//!
//! `quantick-control` is the contract both ends speak; this crate is what a
//! *host* runs on top of it and what used to live in the desktop app although
//! none of it draws: the snapshot projection registry, capability admission,
//! the snapshot-scope catalogue, the idempotency store and the event journal. It has no UI, no network, no
//! async runtime and no clock of its own — time arrives through
//! [`clock::HostClock`] or as an argument — so the headless guard scans it and
//! a change here is tested without building the app.
//!
//! The application keeps its authority table, its capability handlers, the
//! gateway's socket loop and everything that touches a frame, and reaches
//! this crate through the same module paths it used before the move.

pub mod actions;
pub mod admission;
pub mod authority;
pub mod catalogue;
pub mod clock;
pub mod contract;
pub mod dispatch;
pub mod events;
pub mod evidence;
pub mod gateway_limits;
pub mod grant;
pub mod idempotency;
pub mod inventory;
pub mod journal;
pub mod launch;
pub mod projection;
pub mod rate;
pub mod refusal;
#[cfg(test)]
#[path = "../../stores/src/scratch.rs"]
mod scratch;
pub mod system;
pub mod trace;
pub mod wire;

/// The seventh bar the engine's extension tests register.
#[cfg(test)]
#[path = "../../engine/tests/support/seventh_bar.rs"]
mod bar_extension_fixture;

pub mod window_capture;
