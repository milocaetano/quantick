//! The names the app reads the layouts and market files by.
//! The documents and their rules are `quantick_workspace` and `quantick_stores`.

pub(crate) use quantick_stores::layouts::load_or_starter;
pub use quantick_workspace::layout_document::{
    ChartLayout, LayoutBook, LayoutError, LayoutId, MAX_LAYOUT_NAME, MAX_LAYOUTS, SavedOrigin,
    clean_name,
};
pub use quantick_workspace::market_settings::DrawingKey;
