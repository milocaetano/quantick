//! Where the layouts and market files live, and the names the app reads them by.
//! The documents and their rules are `quantick_workspace` and `quantick_stores`.

use std::path::PathBuf;

pub(crate) use quantick_stores::layouts::{LAYOUTS_FILE, load_or_starter};
pub(crate) use quantick_stores::market_settings::MARKET_SETTINGS_FILE;
pub use quantick_workspace::layout_document::{
    ChartLayout, LayoutBook, LayoutError, LayoutId, MAX_LAYOUT_NAME, MAX_LAYOUTS, SavedOrigin,
    clean_name,
};
pub use quantick_workspace::market_settings::DrawingKey;

/// The layouts file this cockpit opens with and writes back to.
#[must_use]
pub(crate) fn default_path() -> PathBuf {
    crate::store_home::path(LAYOUTS_FILE)
}

/// The market store this cockpit opens with. A run pointed at a scratch layouts
/// file and no market file stays beside it: its migration must never write
/// into the trader's home.
#[must_use]
pub(crate) fn market_settings_path() -> PathBuf {
    crate::store_home::path(MARKET_SETTINGS_FILE)
}
