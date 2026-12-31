//! The plugin panel in the drawer: the drawing the scene painter paints, and
//! over it a click, a text field or a list for each of its areas.

use eframe::egui::{self, Rect, Sense, vec2};
use quantick_shell_runtime::plugin_panel::Shown;
use quantick_ui_model::dock::Intent;
use quantick_ui_model::plugin_panel::{Area, AreaKind};

use crate::theme;
use crate::widgets::{IconButton, RAIL_ICON};

/// The strip's plugin buttons; what a press asks of the dock.
pub(super) fn strip(ui: &mut egui::Ui, shown: &Shown, open: bool) -> Option<Intent> {
    let mut picked = None;
    for plugin in &shown.buttons {
        if plugin.more.is_empty() {
            let button = IconButton::new(&plugin.glyph, RAIL_ICON).strong();
            let button = button.active(open && plugin.id == shown.chosen);
            if button.hover_text(&plugin.name).show(ui).clicked() {
                picked = Some(&plugin.id);
            }
            continue;
        }
        crate::menus::button(ui, egui::Button::new(&plugin.glyph), |ui| {
            for behind in &plugin.more {
                if ui.button(&behind.name).clicked() {
                    picked = Some(&behind.id);
                    ui.close();
                }
            }
        });
    }
    let picked = picked?;
    ui.ctx().request_repaint();
    Some(shown.press_button(picked, open))
}

pub(crate) fn show(ui: &mut egui::Ui, shown: &Shown) {
    let palette = theme::get(ui.ctx());
    if let Some(said) = &shown.said {
        ui.colored_label(palette.warn(), said);
    }
    if let Some(form) = &shown.form {
        return super::plugin_settings::show(ui, &mut form.borrow_mut());
    }
    let scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
    scroll.show(ui, |ui| {
        let width = ui.available_width();
        if shown.measure(width, ui.text_style_height(&egui::TextStyle::Body)) {
            ui.ctx().request_repaint();
        }
        let drawing = &shown.drawing;
        let (place, _) = ui.allocate_exact_size(vec2(width, drawing.height), Sense::hover());
        let prims = drawing.placed(&crate::drawings::text::TextFonts(ui.ctx()));
        crate::scene_painter::paint(ui.painter(), place.min, &prims, &palette);
        for area in &drawing.areas {
            let [x, y, width, height] = area.rect;
            let rect = Rect::from_min_size(place.min + vec2(x, y), vec2(width, height));
            act(ui, shown, area, rect);
        }
    });
}

fn escape(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Key {
            key: egui::Key::Escape,
            pressed: true,
            ..
        }
    )
}

/// The widget of one area; its label is what a keyboard or a reader is told.
fn act(ui: &mut egui::Ui, shown: &Shown, area: &Area, rect: Rect) {
    let id = egui::Id::unique(("plugin-panel", &area.id));
    let send = |ctx: &egui::Context, value: Option<String>| {
        shown.act(&area.id, value);
        ctx.request_repaint();
    };
    match &area.kind {
        AreaKind::Press => {
            let pressed = ui.interact(rect, id, Sense::click());
            let kind = egui::Role::Button;
            pressed.widget_info(|| egui::WidgetInfo::labeled(kind, true, &area.label));
            if pressed.hovered() || pressed.has_focus() {
                let edge = ui.visuals().widgets.hovered.fg_stroke;
                ui.painter()
                    .rect_stroke(rect, 3.0, edge, egui::StrokeKind::Inside);
            }
            if pressed.clicked() {
                send(ui.ctx(), None);
            }
        }
        AreaKind::Input(value) => {
            let typed = ui.data(|data| data.get_temp::<String>(id));
            let mut text = typed.unwrap_or_else(|| value.clone());
            let field = egui::TextEdit::singleline(&mut text).id(id);
            let field = ui.put(rect, field).on_hover_text(&area.label);
            // `field.has_focus()` is false while the window is not in front,
            // though the field still takes keys: the draft would be dropped.
            if ui.memory(|memory| memory.has_focus(id)) {
                ui.data_mut(|data| data.insert_temp(id, text));
            } else {
                ui.data_mut(|data| data.remove::<String>(id));
                // Raw: a window painted before may have consumed the key.
                let escaped = ui.input(|input| input.raw.events.iter().any(escape));
                if field.lost_focus() && !escaped && text != *value {
                    send(ui.ctx(), Some(text));
                }
            }
        }
        AreaKind::Choice(value, options) => {
            let place = egui::UiBuilder::new().max_rect(rect);
            ui.scope_builder(place, |ui| {
                let list = crate::menus::button(ui, egui::Button::new(value), |ui| {
                    for option in options {
                        if ui.button(option).clicked() {
                            send(ui.ctx(), Some(option.clone()));
                            ui.close();
                        }
                    }
                });
                list.response.on_hover_text(&area.label);
            });
        }
    }
}

#[cfg(test)]
#[path = "plugin_panel_tests.rs"]
mod tests;
