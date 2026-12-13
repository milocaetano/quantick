//! UI-side indicator state: the columns the renderer reads.
//!
//! The UI's copy of the worker's truth — one [`IndicatorView`] per instance,
//! the [`IndicatorViews`] collection and the [`PaneSizing`] each pane asks
//! for — lives headless in [`quantick_chart::indicator_views`]. This module is
//! the app's address for it, plus the height arithmetic in `panes` that
//! carves the pane band out of a window rect.

pub(crate) mod library;

// The facade re-addresses `quantick_chart::indicator_views` for app callers and
// keeps the egui `panes` split local.
mod pane_rects;
mod panes;

pub(crate) use pane_rects::{
    COLLAPSED_CHEVRON, EXPANDED_CHEVRON, PANE_DISCLOSURE_PX, pane_disclosure_rect, pane_header_rect,
};
pub(crate) use panes::{PaneSlot, split_panes_with_header};
pub(crate) use quantick_chart::indicator_views::{
    IndicatorView, IndicatorViews, MAX_PANES, MIN_PANE_HEIGHT_PX, PaneSizing,
};

#[cfg(test)]
#[path = "mod_tests.rs"]
mod appearance_layout_tests;
