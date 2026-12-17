//! The canvas split: which pane is which, and how the window is shared
//! between the flow chart and the context stack.
//!
//! `PaneSide` is the address every reader of the split uses; the divider's
//! handle and the pane fraction are what it drags against. The bands a pane
//! is cut into are [`quantick_chart::pane_bands`]'s.

use eframe::egui;

pub use quantick_chart_interaction::pane::PaneSide;
pub use quantick_workspace::canvas_layout::clamp_pane_fraction;

/// Half-width of the divider's grab area, which reaches a little into both
/// panes so the handle is catchable without widening the rule itself: 14 px
/// in all around the 1 px rule, the grab the 4 px rule had.
pub const CANVAS_DIVIDER_HANDLE_PX: f32 = 6.5;

/// One visible pane split into its chart body and its layout-tab footer.
#[derive(Clone, Copy)]
pub(crate) struct PaneAreas {
    pub body: egui::Rect,
    pub layout_strip: egui::Rect,
}
