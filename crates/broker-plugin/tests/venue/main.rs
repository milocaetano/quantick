//! The plugin venue against a scripted plugin: one test per decision. No
//! process, no socket.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod amend;
mod bare;
mod exits;
mod exits_at_random;
mod fills;
mod gates;
mod halt;
mod orders;
mod position;
mod protect;
mod protect_at_random;
mod readout;
mod rig;
mod session;
