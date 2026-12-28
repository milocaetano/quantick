//! The lamps left of the workspace buttons, and the card a click opens below
//! one. What they say is a plugin's or the kill switch's; this file paints it.
use eframe::egui;
use quantick_appearance::chrome_scene::{self, LAMP_HEIGHT_PX, LAMP_WIDTH_PX};
use quantick_chart::toolbar_collapse::SEPARATOR_AIR_PX;
use quantick_paper::plugin_api::top_bar::{Act, Card, Lamp, Tone};
use quantick_ui_model::chrome_toolbar::Action;
use quantick_ui_model::lamps::rgb;

use crate::scene_painter::{self, FontMeasure};

/// What a lamp and its air take from the row.
const RUN_PX: f32 = LAMP_WIDTH_PX + SEPARATOR_AIR_PX;
/// What "+N" takes from it.
const MORE_PX: f32 = 28.0;
const CARD_WIDTH_PX: f32 = 420.0;

/// The popup of the lamp `id`'s card, which the harness opens by this.
pub(crate) fn card_id(id: &str) -> egui::Id {
    egui::Id::unique(("lamp-card", id))
}

/// The room the row's other groups leave: for the first lamp once it has a
/// card, and for the count of the others. The kill switch alone folds no group:
/// it takes free room or leaves it to the status line.
pub(super) fn reserved(lamps: &[Lamp]) -> f32 {
    let first = lamps.first().is_some_and(|lamp| lamp.card.is_some());
    let first = if first { RUN_PX } else { 0.0 };
    first + if lamps.len() > 1 { MORE_PX } else { 0.0 }
}

/// Paint the first lamp, the others while there is free room, and how many
/// had none.
pub(super) fn draw(ui: &mut egui::Ui, lamps: &[Lamp], actions: &mut Vec<Action>) {
    let mut left_out = Vec::new();
    for (at, lamp) in lamps.iter().enumerate() {
        let room = if at == 0 { RUN_PX } else { RUN_PX + MORE_PX };
        if (at == 0 && lamp.card.is_some()) || ui.available_width() >= room {
            ui.add_space(SEPARATOR_AIR_PX);
            draw_lamp(ui, lamp, actions);
        } else if at > 0 {
            left_out.push(format!("{} {}", lamp.word, lamp.figures));
        }
    }
    if !left_out.is_empty() {
        ui.add_space(SEPARATOR_AIR_PX);
        ui.label(format!("+{}", left_out.len()))
            .on_hover_text(left_out.join("\n"));
    }
}

fn draw_lamp(ui: &mut egui::Ui, lamp: &Lamp, actions: &mut Vec<Action>) {
    let palette = crate::theme::get(ui.ctx());
    let paint = chrome_scene::Lamp {
        tone: rgb(lamp.tone, palette.resolved.dark),
        solid: lamp.tone == Tone::Stop,
        icon: lamp.icon,
        word: &lamp.word,
        figures: &lamp.figures,
        fill: lamp.fill,
    };
    let ctx = ui.ctx().clone();
    let (typography, measure) = (&palette.resolved.typography, FontMeasure(&ctx, &palette));
    let width = chrome_scene::lamp_width(&paint, typography, &measure);
    let size = egui::vec2(width, LAMP_HEIGHT_PX);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let prims = chrome_scene::lamp(scene_painter::bounds(rect), &paint, typography, &measure);
    scene_painter::paint(&ui.painter_at(rect), egui::Pos2::ZERO, &prims, &palette);
    if lamp.tone == Tone::Wait {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(1));
    }
    let response = response.on_hover_text(&lamp.hover);
    let Some(card) = &lamp.card else { return };
    let id = card_id(lamp.id);
    if response.clicked() {
        egui::Popup::toggle_id(ui.ctx(), id);
    }
    crate::popup::below_widget(ui, id, &response, |ui| {
        if let Some(act) = draw_card(ui, id, card) {
            egui::Popup::close_all(ui.ctx());
            actions.push(Action::LampAct(act));
        }
    });
}

/// Paint `card`; the button pressed.
fn draw_card(ui: &mut egui::Ui, id: egui::Id, card: &Card) -> Option<Act> {
    let palette = crate::theme::get(ui.ctx());
    let faint = |text: &str| {
        egui::RichText::new(text)
            .small()
            .color(palette.text_muted())
    };
    ui.set_width(CARD_WIDTH_PX);
    ui.horizontal(|ui| {
        ui.label(faint(card.title));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(faint(&card.place));
        });
    });
    ui.separator();
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([16.0, 6.0])
        .show(ui, |ui| {
            for row in &card.rows {
                ui.label(row.label);
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(&row.value).strong());
                    ui.label(faint(&row.detail));
                });
                ui.end_row();
            }
        });
    if let Some(why) = &card.why {
        let [r, g, b] = rgb(Tone::Near, palette.resolved.dark).unwrap_or_default();
        let red = egui::Color32::from_rgb(r, g, b);
        ui.add_space(4.0);
        ui.label(egui::RichText::new(why).color(red).strong());
    }
    ui.separator();
    for line in &card.lines {
        ui.label(faint(line));
    }
    ui.separator();
    ui.label(faint(&card.note));
    // One row high: a bare right-to-left layout would take the popup's
    // whole height.
    let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    let pressed = |ui: &mut egui::Ui| {
        let mut pressed = None;
        for act in &card.acts {
            let mut button = ui.button(act.label);
            if let Some(hover) = act.hover {
                button = button.on_hover_text(hover);
            }
            if button.clicked() {
                pressed = Some(*act);
            }
        }
        pressed
    };
    (ui.allocate_ui_with_layout(row, layout, pressed)).inner
}
