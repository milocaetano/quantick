//! The pane's own decoration: the live chip and the lane's divider.

use eframe::egui;

use crate::style::ChartStyle;
use crate::theme;

/// Half-width, in pixels, of the grab area over the live lane's divider.
///
/// The line itself stays a hairline — it marks where the present begins and a
/// thick rule there would read as a wall in the data. The handle around it is
/// what makes it draggable, and the resize cursor is the only thing that says
/// so.
pub const LANE_HANDLE_HALF_WIDTH_PX: f32 = 5.0;

pub use quantick_session::pane_core::lane_rungs;

/// Paint the jump-to-live chip: solid accent, dark ink — the chip language
/// of the price gutter, because this too is a statement about the axis.
/// Accent, not amber: it is a control, not a provenance statement.
pub fn draw_live_chip(painter: &egui::Painter, rect: egui::Rect) {
    let palette = theme::axes(painter.ctx());
    painter.rect_filled(rect, egui::Rounding::same(3.0), palette.accent());
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "» live",
        palette.label_font(11.0),
        palette.chip_ink(),
    );
}

/// Convert an explicit unmultiplied RGBA style colour to egui.
pub fn color32([r, g, b, a]: [u8; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// The canvas background colour `style` asks for.
pub fn background_color(style: &ChartStyle) -> egui::Color32 {
    color32(style.canvas.background_rgba())
}

/// The chart-grid colour `style` asks for. `TRANSPARENT` disables grid painting
/// without branching throughout the axis code.
pub fn grid_color(style: &ChartStyle) -> egui::Color32 {
    style
        .canvas
        .grid_rgba()
        .map_or(egui::Color32::TRANSPARENT, color32)
}
