//! The toolbar's day signal, left of the workspace buttons: a padlock, the
//! word, a bar filling with the day's loss and the figures; a click opens
//! the day card below it. What it says is `quantick_ui_model::discipline`'s.
use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_ui_model::chrome_toolbar::Action;
use quantick_ui_model::discipline::{DayView, Tone};

/// The signal's width, which the toolbar's collapse plan reserves; longer
/// words widen it rather than overlap.
pub(crate) const WIDTH_PX: f32 = 190.0;
/// The bar's widest; it narrows, then hides, before touching the figures.
const BAR_PX: f32 = 56.0;
const AIR_PX: f32 = 8.0;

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
    let font = egui::FontId::proportional(13.0);
    let glyph = if solid { icons::LOCK } else { icons::LOCK_OPEN };
    let text = |text: &str| (ui.painter()).layout_no_wrap(text.to_owned(), font.clone(), ink);
    let (glyph, word, figures) = (text(glyph), text(&signal.label), text(&signal.figures));
    let words = glyph.size().x + 6.0 + word.size().x + AIR_PX + figures.size().x;
    let width = WIDTH_PX.max(words + 2.0 * AIR_PX);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 26.0), egui::Sense::click());
    let painter = ui.painter_at(rect);
    let fill = if solid {
        tone.unwrap_or(ink)
    } else {
        palette.control()
    };
    let stroke = egui::Stroke::new(1.0_f32, tone.unwrap_or_else(|| palette.border()));
    painter.rect(rect, 4.0, fill, stroke);
    let mid = rect.center().y;
    let at = |x: f32, galley: &egui::Galley| egui::pos2(x, mid - galley.size().y / 2.0);
    let word_x = rect.left() + AIR_PX + glyph.size().x + 6.0;
    let figures_x = rect.right() - AIR_PX - figures.size().x;
    let bar_x = word_x + word.size().x + AIR_PX;
    let bar_px = (figures_x - AIR_PX - bar_x).min(BAR_PX);
    if let Some(share) = signal.fill.filter(|_| bar_px >= 16.0) {
        let bar = egui::Rect::from_min_size(egui::pos2(bar_x, mid - 2.5), egui::vec2(bar_px, 5.0));
        painter.rect_filled(bar, 2.5, palette.border());
        let used = egui::Rect::from_min_size(bar.min, egui::vec2(bar_px * share, 5.0));
        painter.rect_filled(used, 2.5, tone.unwrap_or_else(|| palette.text_muted()));
    }
    painter.galley(at(rect.left() + AIR_PX, &glyph), glyph, ink);
    painter.galley(at(word_x, &word), word, ink);
    painter.galley(at(figures_x, &figures), figures, ink);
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
