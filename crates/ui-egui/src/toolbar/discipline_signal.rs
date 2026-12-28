//! The toolbar's day signal, left of the workspace buttons: a padlock, the
//! word, a bar filling with the day's loss and the figures; a click opens
//! the day card below it. What it says is `quantick_ui_model::discipline`'s,
//! the kill switch first; without a day card that one only shows.
use eframe::egui;
use quantick_appearance::chrome_scene::{self, LAMP_HEIGHT_PX};
use quantick_ui_model::chrome_toolbar::Action;
use quantick_ui_model::discipline::{DayView, Tone};

use crate::scene_painter::{self, FontMeasure};

/// The signal's width, which the toolbar's collapse plan reserves.
pub(crate) use quantick_appearance::chrome_scene::LAMP_WIDTH_PX as WIDTH_PX;

/// The day card's popup, which the harness opens by this id.
pub(crate) fn card_id() -> egui::Id {
    egui::Id::unique("discipline-day-card")
}

/// Paint the signal and, while it is open, its card.
pub(crate) fn draw(ui: &mut egui::Ui, day: &DayView, actions: &mut Vec<Action>) {
    let palette = crate::theme::get(ui.ctx());
    let signal = &day.signal;
    let lamp = signal.lamp(palette.resolved.dark);
    let ctx = ui.ctx().clone();
    let (typography, measure) = (&palette.resolved.typography, FontMeasure(&ctx, &palette));
    let width = chrome_scene::lamp_width(&lamp, typography, &measure);
    let size = egui::vec2(width, LAMP_HEIGHT_PX);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let prims = chrome_scene::lamp(scene_painter::bounds(rect), &lamp, typography, &measure);
    scene_painter::paint(&ui.painter_at(rect), egui::Pos2::ZERO, &prims, &palette);
    if signal.tone == Tone::Pause {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(1));
    }
    let response = response.on_hover_text(&signal.hover);
    let Some(card) = &day.card else { return };
    let id = card_id();
    if response.clicked() {
        egui::Popup::toggle_id(ui.ctx(), id);
    }
    crate::popup::below_widget(ui, id, &response, |ui| {
        if let Some(action) = super::discipline_card::draw(ui, card) {
            egui::Popup::close_all(ui.ctx());
            actions.push(action);
        }
    });
}
