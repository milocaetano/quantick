//! The indicator session's public command/effect contract, driven from outside
//! the crate as `ui-egui`'s worker drives it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]
mod alert_fired;
mod poc_builtin;
mod public_session;
mod unloaded_script;
