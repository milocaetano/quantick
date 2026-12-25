//! Indicator plots as a paint list: the committed plot columns, a pane's frame
//! and its axis, and the script drawings, laid out headlessly and handed to the
//! window's one scene painter.
//!
//! Geometry decisions (which rows are visible, where a NaN breaks a line) are
//! small pure helpers; a polyline is one prim per plot segment, never one per
//! bar. NaN cells break a polyline into segments: that is how warmup and
//! conditional plots render as gaps rather than as lies interpolated across
//! missing data.

mod guide;
mod objects;
mod pane;
mod plots;

use quantick_appearance::PremultipliedRgba;
use quantick_appearance::scene::ScenePrim;
use quantick_chart_interaction::viewport::Viewport;

pub use guide::{GUIDE_DASH_PX, GUIDE_GAP_PX, guide_scene};
pub use objects::{ObjectFrame, objects_scene};
pub use pane::{LaneFrame, LaneWindow, PaneFrame, pane_scene};
pub use plots::overlays_scene;

use crate::flow_geometry::FlowRect;

/// Where plot row `r` draws on the x-axis, shared with the candles: rows map
/// 1:1 onto bar slots, and the preview value onto the forming bar's slot.
pub struct PlotX<'a> {
    pub viewport: &'a Viewport,
    /// Right edge of the candles' pane (the lane divider or the chart right).
    pub right: f32,
    /// Total slots (closed bars + forming bar), the candles' own `total`.
    pub total: usize,
}

impl PlotX<'_> {
    pub(crate) fn x(&self, row: usize) -> f32 {
        self.viewport.x_center(row, self.right, self.total)
    }

    pub(crate) fn slot_width(&self) -> f32 {
        self.viewport.candle_width()
    }
}

/// The bars a frame draws: the visible `start..end` rows and the slot of the
/// forming bar, when it is visible.
#[derive(Debug, Clone, Copy)]
pub struct PlotWindow {
    pub start: usize,
    pub end: usize,
    pub partial_slot: Option<usize>,
}

/// The prims one clip and one surface palette cover, painted in this order
/// with the others of a pane.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SceneLayer {
    /// Everything past this box is cut away; `None` leaves the painter's clip.
    pub clip: Option<FlowRect>,
    /// Resolved against the surface-aware axis palette, not the pane's own.
    pub axes: bool,
    pub prims: Vec<ScenePrim>,
}

/// The primitives `layers` draw, all clips together.
#[must_use]
pub fn primitive_count(layers: &[SceneLayer]) -> usize {
    layers.iter().map(|layer| layer.prims.len()).sum()
}

/// A straight-alpha plot colour as the painter's bytes.
pub(crate) fn rgba(color: quantick_indicators::Rgba8) -> PremultipliedRgba {
    quantick_appearance::color::rgba_unmultiplied(color.r, color.g, color.b, color.a)
}

#[cfg(test)]
mod tests;
