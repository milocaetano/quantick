//! One chart pane: everything that answers "what is on this canvas".
//!
//! A pane owns the bar series it aggregates, the viewport and price scale it is
//! read through, the drawings anchored to its bar indices and the indicator
//! slots computed over it. What it deliberately does *not* own is the market
//! feeding it — feed channels, connection state and notices belong to the tab
//! around it — or the window chrome (menus, toolbar, dock, status bar), which
//! belongs to the application around that.
//!
//! That split is what lets one tab hold two panes over the same trades: a flow
//! pane and a time-frame pane, the split view. Every egui interaction id a pane registers is derived from
//! [`ChartPane::id`] for the same reason — two panes registering one id would
//! share a drag.

mod axes_and_panes;
mod canvas_gestures;
pub(crate) mod canvas_split;
mod context_menu;
mod draw_chart;
mod draw_frame;
mod flow_drawing;
mod frame_layout;
pub(crate) mod frame_stages;
pub(crate) mod gesture_input;
pub(crate) mod lane_rail;
mod render_registry;
pub(crate) fn registered_layers() -> quantick_layers::LayerRegistry {
    render_registry::standard().layers()
}
mod menu_renderer;
mod menus;
mod objects_menu;
mod pointer_hit;
mod primary_button;
mod quick_range;

/// Every sub-struct of a pane is `Pane*`, without exception: prefixing only
/// where the bare noun clashes is how one ends up beside a `PaneFrame`.
pub use context_menu::PaneContextMenu;
pub use quantick_stores::footprint_presentation::PaneFootprint;
pub use quantick_ui_model::pane_frame::PaneFrame;

/// The canvas split and the shared-mark contract keep their public paths
/// here: the tab, the layouts and the control plane name them as `pane::`.
pub(crate) use canvas_split::split_handle;
pub use canvas_split::{CANVAS_DIVIDER_HANDLE_PX, PaneSide, clamp_pane_fraction};
pub(crate) use pointer_hit::PaneHitTest;
pub(crate) use pointer_hit::{ControlDrawingHit, ControlPointerHit};
pub(crate) use quantick_drawings::gesture::SharedSource;
use quantick_drawings::gesture::{self, SharedPointer};
pub use quantick_drawings::gesture::{PaneIndex, SharedInteraction, SharedPick};

// The pane's own vocabulary, one leaf per question: the pane itself in
// `chart_pane`, what surrounds its plot area in `chrome`, the pane's
// decoration in `painting` and the axis claims in `price_axis`. The leaves
// are private, so the names below stay the only address for all of them.
mod chart_pane;
mod chrome;
mod painting;
mod price_axis;

pub use chart_pane::ChartPane;
pub(crate) use chart_pane::{SideChrome, SideRowChrome};
pub use chrome::PaneChrome;
use painting::{LANE_HANDLE_HALF_WIDTH_PX, draw_live_chip};
pub use painting::{background_color, grid_color};
use price_axis::PriceAxisClaims;
pub(crate) use price_axis::PriceAxisLevel;
// The compass is painted by several of the leaves and by the axes registry,
// which all reach it as `pane::PointerCompass`.
use quantick_chart::pointer_compass::PointerCompass;
use quantick_drawings::gesture::DrawPass;

#[cfg(test)]
mod tests;
