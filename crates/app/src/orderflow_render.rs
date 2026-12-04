//! Modular `egui` renderer for the Bookmap-style order-flow projection.
//!
//! This module deliberately owns only pixels. Book synchronization, grouping,
//! aggression clustering and the conservative association between trades and
//! book reductions live in the pure `orderflow` modules. Keeping that boundary
//! lets themes and visual effects evolve without changing market-data facts.

#[cfg(test)]
use eframe::egui;

mod flow_cache;
mod flow_execution;
mod flow_perimeter;
pub(crate) use flow_cache::cached_flow;
pub(crate) use flow_execution::FlowDrawing;
pub(crate) use flow_perimeter::draw_flow_perimeters;
mod layout;

pub(crate) use layout::{EguiRect, ProjectedLayout, RenderContext, flow_rect, lane_divider_x};
pub(crate) use quantick_orderflow::config::painting::PIE_START_ANGLE;
/// A pane's tape rebuilds, run on its own thread.
pub(crate) type PaneTapeRebuilds = quantick_orderflow::projection::TapeRebuilds<
    quantick_orderflow::projection::RebuildThread<crate::worker_progress::OsThreads>,
>;

pub(crate) use quantick_orderflow::config::theme::{
    LEGEND_HEADER_CLEARANCE_PX, OrderflowRenderStyle, ThemeBubbleRgb,
};
#[cfg(test)]
fn premultiplied([r, g, b, a]: [u8; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_premultiplied(r, g, b, a)
}
