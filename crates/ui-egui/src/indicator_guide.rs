//! Price-hover guides owned by individual non-price indicator panes.

use eframe::egui;
use quantick_chart::indicator_scene::guide_scene;

use crate::{scene_painter, theme};

pub(crate) const LABEL: &str = "Mouse vertical line";

/// Blit the guide `quantick_chart` lays out at an already-resolved x, in the
/// pane's own surface palette.
pub(crate) fn paint(painter: &egui::Painter, rect: egui::Rect, x: f32) {
    let palette = theme::get(painter.ctx());
    let prims = guide_scene(scene_painter::flow_rect(rect), x, &palette.resolved);
    scene_painter::paint(painter, egui::Pos2::ZERO, &prims, &palette);
}

/// The menu and automated action both choose an explicit resulting state.
pub(crate) fn menu(response: &egui::Response, enabled: bool) -> Option<bool> {
    let mut next = None;
    crate::menus::context_menu(response, |ui| {
        let mut checked = enabled;
        if ui.checkbox(&mut checked, LABEL).changed() {
            next = Some(checked);
            ui.close();
        }
    });
    next
}

#[cfg(test)]
#[path = "indicator_guide_tests.rs"]
mod indicator_guide_tests;
