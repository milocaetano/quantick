//! The day card under the toolbar's signal: the day rule by rule, why
//! entries stop, every route, and the door to the Discipline window. Its
//! words are `quantick_ui_model::discipline::DayCard`, the read
//! `trade.lock.read` answers.
use eframe::egui;
use quantick_ui_model::chrome_toolbar::Action;
use quantick_ui_model::discipline::{DayCard, LOCK_NOW, LOCK_NOW_HOVER, Tone};

const WIDTH_PX: f32 = 420.0;

/// Paint `card`; the action of the button pressed.
pub(crate) fn draw(ui: &mut egui::Ui, card: &DayCard) -> Option<Action> {
    let palette = crate::theme::get(ui.ctx());
    let faint = |text: &str| {
        egui::RichText::new(text)
            .small()
            .color(palette.text_muted())
    };
    ui.set_width(WIDTH_PX);
    ui.horizontal(|ui| {
        ui.label(faint("DISCIPLINE · TODAY"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(faint(&card.route));
        });
    });
    ui.separator();
    egui::Grid::new("discipline-day-card")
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
        let [r, g, b] = Tone::Near.rgb(palette.resolved.dark).unwrap_or_default();
        let red = egui::Color32::from_rgb(r, g, b);
        ui.add_space(4.0);
        ui.label(egui::RichText::new(why).color(red).strong());
    }
    ui.separator();
    for line in &card.routes {
        ui.label(faint(line));
    }
    ui.separator();
    ui.label(faint(&card.note));
    // One row high: a bare right-to-left layout would take the popup's
    // whole height.
    let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    let pressed = |ui: &mut egui::Ui| {
        let rules = ui.button("Discipline rules…").clicked();
        let lock = ui.button(LOCK_NOW).on_hover_text(LOCK_NOW_HOVER).clicked();
        (rules.then_some(Action::OpenDiscipline)).or(lock.then_some(Action::LockNow))
    };
    (ui.allocate_ui_with_layout(row, layout, pressed)).inner
}
