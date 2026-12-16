//! Chart-layer policy and registration, independent of any renderer or window.
//! External feature switches stay with their owners; transitions return typed
//! writes instead of mirroring those owners' state.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable
    )
)]

mod builtins;
mod candle_aggression;
mod constants;
mod descriptor;
mod document;
mod owners;
mod persistence;
mod recipe;
mod state;

pub use descriptor::*;
pub use document::*;
pub use owners::*;
pub use persistence::*;
pub use recipe::*;
pub use state::*;

/// The durable filename of a layer-visibility document.
pub const LAYERS_FILE: &str = "chart-layers.toml";

pub fn validate(text: &str) -> Result<(), DocumentError> {
    LayerDocument::parse(text).map(|_| ())
}
