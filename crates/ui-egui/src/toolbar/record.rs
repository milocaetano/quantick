//! The record icon beside the market button and its popover. The words and the
//! choice between them are `quantick_ui_model::chrome_toolbar::record`.

use eframe::egui;
use quantick_appearance::Token;
use quantick_ui_model::chrome_toolbar::record::{Button, Record, Tone};

use super::ToolbarAction;
use crate::theme;

pub(super) const WIDTH_PX: f32 = 26.0;
const DOT_RADIUS_PX: f32 = 4.5;
const POPOVER_WIDTH_PX: f32 = 300.0;
const HOVER: &str = "Record this market for replay";

/// A press only opens the popover; its button is what acts.
pub(super) fn draw(ui: &mut egui::Ui, record: &Record, actions: &mut Vec<ToolbarAction>) {
    let palette = theme::get(ui.ctx());
    let (fill, dot) = match record.tone() {
        Tone::Stopped => (None, Token::Rec),
        Tone::Recording => (Some(Token::Rec), Token::ChipInk),
        Tone::Problem => (Some(Token::Amber), Token::ChipInk),
    };
    let mut door =
        egui::Button::new("").min_size(egui::vec2(WIDTH_PX, ui.spacing().interact_size.y));
    if let Some(fill) = fill {
        door = door.fill(*palette.get(fill));
    }
    let seen = egui::Id::unique(("record_seen", ui.ctx().viewport_id(), record.tab));
    let shown = crate::menus::button(ui, door, |ui| popover(ui, record, seen, actions));
    let center = shown.response.rect.center();
    ui.painter()
        .circle_filled(center, DOT_RADIUS_PX, *palette.get(dot));
    if shown.inner.is_none() {
        ui.data_mut(|data| data.remove::<bool>(seen));
        shown.response.on_hover_text(HOVER);
    }
}

fn popover(ui: &mut egui::Ui, record: &Record, seen: egui::Id, actions: &mut Vec<ToolbarAction>) {
    // Opened like a menu, this would inherit flat buttons and justified text.
    ui.reset_style();
    ui.set_width(POPOVER_WIDTH_PX);
    if record.status.recording {
        ui.data_mut(|data| data.insert_temp(seen, true));
    }
    let saw = ui.data(|data| data.get_temp(seen)).unwrap_or(false);
    let face = record.face(saw);
    ui.vertical(|ui| {
        ui.add(egui::Label::new(face.text).wrap());
        if let Some(detail) = face.detail {
            ui.label(egui::RichText::new(detail).color(theme::get(ui.ctx()).text_muted()));
        }
    });
    ui.add_space(ui.spacing().item_spacing.y);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        if ui.button(face.button.label()).clicked() {
            actions.push(record.press(face.button));
            if face.button == Button::OpenReplay {
                ui.close();
            }
        }
    });
}
