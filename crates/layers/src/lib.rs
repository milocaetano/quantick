//! Chart-layer policy and registration, independent of any renderer or window.
//! External feature switches stay with their owners; transitions return typed
//! writes instead of mirroring those owners' state.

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

pub fn validate(text: &str) -> Result<(), String> {
    LayerDocument::parse(text)
        .map(|_| ())
        .map_err(|error| error.to_string())
}
