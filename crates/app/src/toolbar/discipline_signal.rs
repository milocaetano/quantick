//! The toolbar's day signal, left of the workspace buttons: a padlock, the
//! word, a bar filling with the day's loss and the figures; a click opens
//! the day card below it. What it says is `quantick_ui_model::discipline`'s.
use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_ui_model::chrome_toolbar::Action;
use quantick_ui_model::discipline::{DayView, Tone};

/// The signal's width, which the toolbar's collapse plan reserves.
pub(crate) const WIDTH_PX: f32 = 190.0;
const BAR_PX: f32 = 56.0;

/// The day card's popup, which the harness opens by this id.
pub(crate) fn card_id() -> egui::Id {
    egui::Id::new("discipline-day-card")
}

/// Paint the signal and, while it is open, its card.
pub(crate) fn draw(ui: &mut egui::Ui, day: &DayView, actions: &mut Vec<Action>) {
    let palette = crate::theme::get(ui.ctx());
    let signal = &day.signal;
    let dark = palette.resolved.dark;
    let tone = (signal.tone.rgb(dark)).map(|[r, g, b]| egui::Color32::from_rgb(r, g, b));
    let solid = signal.tone == Tone::Locked;
    let ink = match tone {
        _ if solid => egui::Color32::WHITE,
        Some(colour) => colour,
        None => palette.text_muted(),
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(WIDTH_PX, 26.0), egui::Sense::click());
    let painter = ui.painter_at(rect);
    let fill = if solid {
        tone.unwrap_or(ink)
    } else {
        palette.control()
    };
    let stroke = egui::Stroke::new(1.0_f32, tone.unwrap_or_else(|| palette.border()));
    painter.rect(rect, 4.0, fill, stroke);
    let font = egui::FontId::proportional(13.0);
    let mid = rect.center().y;
    let glyph = if solid { icons::LOCK } else { icons::LOCK_OPEN };
    let left = egui::pos2(rect.left() + 8.0, mid);
    let glyph_end = painter.text(left, egui::Align2::LEFT_CENTER, glyph, font.clone(), ink);
    let word_at = egui::pos2(glyph_end.right() + 6.0, mid);
    let word = painter.text(
        word_at,
        egui::Align2::LEFT_CENTER,
        &signal.label,
        font.clone(),
        ink,
    );
    if let Some(share) = signal.fill {
        let bar = egui::Rect::from_min_size(
            egui::pos2(word.right() + 8.0, mid - 2.5),
            egui::vec2(BAR_PX, 5.0),
        );
        painter.rect_filled(bar, 2.5, palette.border());
        let used = egui::Rect::from_min_size(bar.min, egui::vec2(BAR_PX * share, 5.0));
        painter.rect_filled(used, 2.5, tone.unwrap_or_else(|| palette.text_muted()));
    }
    let right = egui::pos2(rect.right() - 8.0, mid);
    painter.text(
        right,
        egui::Align2::RIGHT_CENTER,
        &signal.figures,
        font,
        ink,
    );
    if signal.tone == Tone::Pause {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(1));
    }
    let response = response.on_hover_text(&signal.hover);
    let id = card_id();
    if response.clicked() {
        ui.memory_mut(|memory| memory.toggle_popup(id));
    }
    let close = egui::PopupCloseBehavior::CloseOnClickOutside;
    egui::popup::popup_below_widget(ui, id, &response, close, |ui| {
        if super::discipline_card::draw(ui, &day.card) {
            ui.memory_mut(|memory| memory.close_popup());
            actions.push(Action::OpenDiscipline);
        }
    });
}
