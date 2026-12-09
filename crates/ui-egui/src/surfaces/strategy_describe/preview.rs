//! The pinned close series and each signal at its original slot.
use eframe::egui;
use quantick_ui_model::strategy_describe::{HistoricalClose, Marker, preview_scene};

use crate::scene_painter::{self, boxed, premultiplied};

pub(super) fn plot(ui: &mut egui::Ui, history: &[HistoricalClose], markers: &[Marker]) {
    if history.is_empty() {
        return;
    }
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 96.0), egui::Sense::hover());
    let palette = crate::theme::get(ui.ctx());
    let prims = preview_scene::plot_scene(
        boxed(rect),
        history,
        markers,
        premultiplied(ui.visuals().faint_bg_color).into(),
        premultiplied(ui.visuals().text_color()).into(),
    );
    scene_painter::paint(&ui.painter_at(rect), egui::Pos2::ZERO, &prims, &palette);
}
