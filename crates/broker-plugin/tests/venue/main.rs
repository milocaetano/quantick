//! The plugin venue against a scripted plugin: one test per decision. No
//! process, no socket. [`rig::Rig`] fails any test in which an order id or a
//! flatten request leaves twice.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod entries;
mod exits;
mod orders;
mod parity;
mod rig;
mod state;
