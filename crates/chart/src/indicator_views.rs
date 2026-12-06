//! UI-side indicator state: the columns the renderer reads.
//!
//! The worker owns the truth (the [`IndicatorHost`]); this module owns the
//! UI's *copy* of it, kept in sync by applying the session's
//! [`IndicatorEvent`] deltas each frame. No locks near the render path.
//!
//! [`IndicatorHost`]: quantick_indicators::IndicatorHost
//! [`IndicatorEvent`]: crate::indicator_session::IndicatorEvent

// The leaves are private: the re-exports below are this module's address.
mod bottom_scale;
mod column_hit;
pub mod legend;
pub use bottom_scale::BottomScale;
pub use column_hit::{COLUMNS_WIDTH_FRAC, ColumnPick, PLOT_PICK_TOLERANCE_PX};
mod pane_layout;
mod pane_sizing;
mod pane_values;
pub use pane_layout::{
    BASE_PANE_HEADER_PX, MIN_CHART_HEIGHT_PX, StackedPane, format_value, pane_heights, stack_panes,
};
pub use pane_values::{last_value, pane_auto_range};
mod view;
mod views;

pub use pane_sizing::{COLLAPSED_PANE_HEIGHT_PX, MIN_PANE_HEIGHT_PX, PANE_HEIGHT_FRAC, PaneSizing};
pub use view::{IndicatorView, MAX_PANES};
pub use views::IndicatorViews;

#[cfg(test)]
#[path = "indicator_views_tests.rs"]
mod tests;
