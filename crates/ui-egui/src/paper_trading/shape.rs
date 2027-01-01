//! The trading panel's shapes: the label column, cards, segments and the rows
//! that open. Layout only; every colour is a theme token.

use eframe::egui;
use egui_phosphor::regular::{CARET_DOWN, CARET_RIGHT};
use quantick_appearance::Token;

use crate::theme;

/// The muted label column every field lines up on.
const LABEL_WIDTH: f32 = 72.0;
/// One height for fields, segments and selectors.
pub(super) const FIELD_HEIGHT: f32 = 30.0;
/// The corner of fields and buttons.
pub(super) const RADIUS: u8 = 5;
/// A shut row's height: still a comfortable press.
const ROW_HEIGHT: f32 = 26.0;

/// `text` in the app's bold face; only brighter before the fonts are installed.
pub(crate) fn bold(ui: &egui::Ui, text: egui::RichText) -> egui::RichText {
    let family = egui::FontFamily::Name("note-sans-bold".into());
    if ui.ctx().fonts(|fonts| fonts.families().contains(&family)) {
        text.family(family)
    } else {
        text.strong()
    }
}

/// The light line of the panel's card borders and row separators.
fn line(palette: &theme::Palette) -> egui::Stroke {
    egui::Stroke::new(1.0_f32, *palette.get(Token::PanelCaptionRule))
}

/// A light line across the panel.
pub(super) fn rule(ui: &mut egui::Ui) {
    let line = line(&theme::get(ui.ctx()));
    let size = egui::vec2(ui.available_width(), 1.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, line);
}

/// A label in its column, then `content` across the rest of the row.
pub(super) fn field_row<R>(
    ui: &mut egui::Ui,
    label: &str,
    hover: Option<&str>,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let palette = theme::get(ui.ctx());
    ui.horizontal(|ui| {
        let text = egui::RichText::new(label).color(palette.text_muted());
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let size = egui::vec2(LABEL_WIDTH, FIELD_HEIGHT);
        ui.allocate_ui_with_layout(size, layout, |ui| {
            ui.set_min_size(size);
            let response = ui.label(text);
            if let Some(hover) = hover {
                response.on_hover_text(hover);
            }
        });
        ui.spacing_mut().interact_size.y = FIELD_HEIGHT;
        content(ui)
    })
    .inner
}

/// A bordered block on the panel's ground.
pub(super) fn card(palette: &theme::Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(palette.control())
        .stroke(line(palette))
        .corner_radius(egui::CornerRadius::same(RADIUS + 2))
        .inner_margin(egui::Margin::same(10))
}

/// Equal segments across the row, one of them on. Answers the one pressed.
pub(super) fn segments(ui: &mut egui::Ui, choices: [(&str, bool, &str); 3]) -> Option<usize> {
    let palette = theme::get(ui.ctx());
    let width = ui.available_width() / 3.0;
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (at, (label, on, hover)) in choices.into_iter().enumerate() {
            let (fill, ink) = if on {
                (palette.accent(), palette.chip_ink())
            } else {
                (palette.control(), palette.text_primary())
            };
            let [west, east] = [at == 0, at == 2].map(|end| if end { RADIUS } else { 0 });
            let text = egui::RichText::new(label).color(ink);
            let button = egui::Button::new(if on { bold(ui, text) } else { text })
                .fill(fill)
                .stroke(egui::Stroke::new(1.0_f32, palette.border()))
                .corner_radius(egui::CornerRadius {
                    nw: west,
                    sw: west,
                    ne: east,
                    se: east,
                });
            let size = [width, FIELD_HEIGHT];
            if ui.add_sized(size, button).on_hover_text(hover).clicked() {
                picked = Some(at);
            }
        }
    });
    picked
}

/// A row that opens on a press, showing its current value while shut.
pub(super) fn section_row(
    ui: &mut egui::Ui,
    title: &str,
    (value, warn): (&str, bool),
    open: bool,
) -> bool {
    let palette = theme::get(ui.ctx());
    rule(ui);
    let caret = if open { CARET_DOWN } else { CARET_RIGHT };
    let ink = if warn {
        palette.warn()
    } else {
        palette.text_muted()
    };
    let value = egui::RichText::new(format!("{value}  {caret}")).color(ink);
    let button = egui::Button::new(egui::RichText::new(title).color(palette.text_primary()))
        .right_text(value)
        .frame(false)
        .min_size(egui::vec2(ui.available_width(), ROW_HEIGHT));
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = ROW_HEIGHT;
        ui.add(button).clicked()
    })
    .inner
}
