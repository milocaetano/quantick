//! Where the order-flow geometry ([`quantick_chart::flow_geometry`]) meets
//! egui's boxes: the painters left in this module read a [`RenderContext`]
//! (built by the chart crate's scene builders) and its [`ProjectedLayout`]
//! through [`EguiRect`], so the pixel mapping stays one.

use eframe::egui;
use quantick_chart::flow_geometry::FlowRect;
pub(crate) use quantick_chart::flow_geometry::{ProjectedLayout, lane_divider_x};
pub(crate) use quantick_chart::flow_scene::context::RenderContext;

/// A geometry box as egui's: the painters' side of the crossing.
pub(crate) trait EguiRect {
    fn egui(self) -> egui::Rect;
}

impl EguiRect for FlowRect {
    fn egui(self) -> egui::Rect {
        egui::Rect::from_min_max(
            egui::pos2(self.left, self.top),
            egui::pos2(self.right, self.bottom),
        )
    }
}

/// An egui box as the geometry's: the window's side of the crossing.
#[must_use]
pub(crate) fn flow_rect(rect: egui::Rect) -> FlowRect {
    FlowRect {
        left: rect.left(),
        top: rect.top(),
        right: rect.right(),
        bottom: rect.bottom(),
    }
}
