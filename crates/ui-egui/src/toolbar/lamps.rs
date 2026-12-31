//! The lamps left of the workspace buttons, and the card a click opens below
//! one. What they say is a plugin's or the kill switch's; this file paints it.
use eframe::egui;
use quantick_appearance::chrome_scene::{self, LAMP_HEIGHT_PX};
use quantick_chart::toolbar_collapse::SEPARATOR_AIR_PX;
use quantick_paper::plugin_api::top_bar::{Act, Card, Tone};
use quantick_ui_model::chrome_toolbar::Action;
use quantick_ui_model::lamps::{RowLamp, fits, rgb};

use crate::scene_painter::{self, FontMeasure};

const CARD_WIDTH_PX: f32 = 420.0;

/// The popup of the lamp `id`'s card, which the harness opens by this.
pub(crate) fn card_id(id: &str) -> egui::Id {
    egui::Id::unique(("lamp-card", id))
}

/// Where a script lamp's click leaves its plugin's id for the window.
pub(crate) fn pressed_id() -> egui::Id {
    egui::Id::unique("script-lamp-pressed")
}

/// Paint the first lamp, the others while there is free room, and how many
/// had none.
pub(super) fn draw(ui: &mut egui::Ui, lamps: &[RowLamp], actions: &mut Vec<Action>) {
    let mut left_out = Vec::new();
    for (at, lamp) in lamps.iter().enumerate() {
        if fits(at, lamp, ui.available_width()) {
            ui.add_space(SEPARATOR_AIR_PX);
            draw_lamp(ui, lamp, actions);
        } else if at > 0 {
            let words = lamp.scene(false);
            left_out.push(format!("{} {}", words.word, words.figures));
        }
    }
    if !left_out.is_empty() {
        ui.add_space(SEPARATOR_AIR_PX);
        ui.label(format!("+{}", left_out.len()))
            .on_hover_text(left_out.join("\n"));
    }
}

fn draw_lamp(ui: &mut egui::Ui, lamp: &RowLamp, actions: &mut Vec<Action>) {
    let palette = crate::theme::get(ui.ctx());
    let paint = lamp.scene(palette.resolved.dark);
    let ctx = ui.ctx().clone();
    let (typography, measure) = (&palette.resolved.typography, FontMeasure(&ctx, &palette));
    let width = chrome_scene::lamp_width(&paint, typography, &measure);
    let size = egui::vec2(width, LAMP_HEIGHT_PX);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let prims = chrome_scene::lamp(scene_painter::bounds(rect), &paint, typography, &measure);
    scene_painter::paint(&ui.painter_at(rect), egui::Pos2::ZERO, &prims, &palette);
    let response = response.on_hover_text(lamp.hover());
    if let RowLamp::Script(script) = lamp
        && response.clicked()
    {
        ui.data_mut(|data| data.insert_temp(pressed_id(), script.plugin.clone()));
    }
    let RowLamp::Own(own) = lamp else { return };
    if own.tone == Tone::Wait {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(1));
    }
    let Some(card) = &own.card else { return };
    let id = card_id(own.id);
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
