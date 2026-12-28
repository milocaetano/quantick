//! The canvas split: which pane is which, and how the window is shared
//! between the flow chart and the context stack.
//!
//! `PaneSide` is the address every reader of the split uses; the divider's
//! handle and the pane fraction are what it drags against. The bands a pane
//! is cut into are [`quantick_chart::pane_bands`]'s.

pub use quantick_chart_interaction::pane::PaneSide;
pub use quantick_workspace::canvas_layout::clamp_pane_fraction;

/// How far the divider's grab area reaches into each pane beside it: 14 px in
/// all with the 6 px divider.
pub const CANVAS_DIVIDER_HANDLE_PX: f32 = 4.0;
