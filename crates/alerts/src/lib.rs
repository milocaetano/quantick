//! Headless alert definitions and injected observation ports.
//! No scaffold command reports success before its implementation is installed.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable
    )
)]

pub mod book;
pub mod input;
mod invariant;
pub mod observer;
pub mod operators;
pub mod sound;
pub mod spec;
pub use book::*;
pub use input::*;
pub use spec::*;
pub mod delivery;
