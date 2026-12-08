//! The equity curve: one caption and one hover box per walk, laid out by
//! `quantick_paper::report::curve_scene` and blitted in the window's palette.

use eframe::egui;

use super::{CURVE_GRID_RESERVE_PX, CURVE_MAX_H_PX, ReportView};
use crate::paper_chrome::caption;
use crate::{scene_painter, theme};
use quantick_paper::report::EquityWalk;
use quantick_paper::report::curve_scene::curve_scene;

/// Units that never add up stack one curve each, sharing the height.
pub(super) fn draw_equity_curve(ui: &mut egui::Ui, view: &ReportView, floor: f32) {
    if view.rows.is_empty() {
        return;
    }
    let count = view.equity.walks().len() as f32;
    let height = ((ui.available_height() - CURVE_GRID_RESERVE_PX) / count)
        .clamp(floor / count, CURVE_MAX_H_PX / count);
    for walk in view.equity.walks() {
        draw_walk(ui, view, walk, height);
    }
}

fn draw_walk(ui: &mut egui::Ui, view: &ReportView, walk: &EquityWalk, height: f32) {
    let palette = theme::get(ui.ctx());
    ui.label(caption(&palette, &walk.caption()));
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let bounds = [rect.left(), rect.top(), rect.right(), rect.bottom()];
    let pointer = response.hover_pos().map(<[f32; 2]>::from);
    let measure = scene_painter::FontMeasure(ui.ctx(), &palette);
    let prims = curve_scene(view, walk, bounds, pointer, &palette.resolved, &measure);
    scene_painter::paint(&ui.painter_at(rect), egui::Pos2::ZERO, &prims, &palette);
}
