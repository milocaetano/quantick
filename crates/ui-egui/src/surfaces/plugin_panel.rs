//! The plugin panel in the drawer: the drawing the scene painter paints, and
//! over it a click, a text field or a list for each of its areas. What was
//! acted on is kept for the next frame's settle, which sends it.

use eframe::egui::{self, Rect, Sense, vec2};
use quantick_shell_runtime::plugin_panel::{self as host, PanelHand, Shown};
use quantick_ui_model::plugin_panel::{Area, AreaKind};

use crate::theme;

#[derive(Clone)]
enum Asked {
    Press(String, Option<String>),
    Plugin(String),
}

/// Send what was acted on last frame; the panel while a plugin has one.
pub(crate) fn settle<H: PanelHand + ?Sized>(
    open: bool,
    host: &mut H,
    ctx: &egui::Context,
) -> Option<Shown> {
    let asked = ctx.data_mut(|data| data.remove_temp::<Vec<Asked>>(asked_key()));
    for asked in asked.into_iter().flatten() {
        match asked {
            Asked::Press(id, value) => host::press(host, &id, value.as_deref()),
            Asked::Plugin(id) => host::choose(host, &id),
        }
    }
    if let Some((width, line)) = ctx.data(|data| data.get_temp::<(f32, f32)>(size_key())) {
        host::resize(host, width, line);
    }
    host::shown(host, open)
}

/// The list of plugins with a screen, in the tab's title, when there are several.
pub(crate) fn title(ui: &mut egui::Ui, shown: &Shown) {
    if shown.folders.len() < 2 {
        return;
    }
    let names = shown.folders.iter().map(|(id, name)| (id, name));
    if let Some(id) = menu(ui, &shown.title, names) {
        send(ui.ctx(), Asked::Plugin(id));
    }
}

/// A plain menu under `label`; the value of the row picked.
fn menu<'a>(
    ui: &mut egui::Ui,
    label: &str,
    rows: impl Iterator<Item = (&'a String, &'a String)>,
) -> Option<String> {
    let mut picked = None;
    crate::menus::button(ui, egui::Button::new(label), |ui| {
        for (value, name) in rows {
            if ui.button(name).clicked() {
                picked = Some(value.clone());
                ui.close();
            }
        }
    });
    picked
}

pub(crate) fn show(ui: &mut egui::Ui, shown: &Shown) {
    let palette = theme::get(ui.ctx());
    if let Some(said) = &shown.said {
        ui.colored_label(palette.sell(), said);
    }
    let scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
    scroll.show(ui, |ui| {
        let size = (
            ui.available_width(),
            ui.text_style_height(&egui::TextStyle::Body),
        );
        if ui.data(|data| data.get_temp(size_key())) != Some(size) {
            ui.data_mut(|data| data.insert_temp(size_key(), size));
            ui.ctx().request_repaint();
        }
        let drawing = &shown.drawing;
        let (place, _) = ui.allocate_exact_size(vec2(size.0, drawing.height), Sense::hover());
        crate::scene_painter::paint(ui.painter(), place.min, &drawing.prims, &palette);
        for area in &drawing.areas {
            let [x, y, width, height] = area.rect;
            let rect = Rect::from_min_size(place.min + vec2(x, y), vec2(width, height));
            act(ui, area, rect);
        }
    });
}

/// The widget of one area; its label is what a keyboard or a reader is told.
fn act(ui: &mut egui::Ui, area: &Area, rect: Rect) {
    let id = egui::Id::unique(("plugin-panel", &area.id));
    match &area.kind {
        AreaKind::Press => {
            let pressed = ui.interact(rect, id, Sense::click());
            let kind = egui::WidgetType::Button;
            pressed.widget_info(|| egui::WidgetInfo::labeled(kind, true, &area.label));
            if pressed.hovered() || pressed.has_focus() {
                let edge = ui.visuals().widgets.hovered.fg_stroke;
                ui.painter()
                    .rect_stroke(rect, 3.0, edge, egui::StrokeKind::Inside);
            }
            if pressed.clicked() {
                send(ui.ctx(), Asked::Press(area.id.clone(), None));
            }
        }
        AreaKind::Input(value) => {
            let typed = ui.data(|data| data.get_temp::<String>(id));
            let mut text = typed.unwrap_or_else(|| value.clone());
            let field = egui::TextEdit::singleline(&mut text).id(id);
            let field = ui.put(rect, field).on_hover_text(&area.label);
            if field.has_focus() {
                ui.data_mut(|data| data.insert_temp(id, text));
            } else {
                ui.data_mut(|data| data.remove::<String>(id));
                if field.lost_focus() && text != *value {
                    send(ui.ctx(), Asked::Press(area.id.clone(), Some(text)));
                }
            }
        }
        AreaKind::Choice(value, options) => {
            let rows = options.iter().map(|option| (option, option));
            let place = egui::UiBuilder::new().max_rect(rect);
            let picked = ui.scope_builder(place, |ui| menu(ui, value, rows));
            picked.response.on_hover_text(&area.label);
            if let Some(chosen) = picked.inner {
                send(ui.ctx(), Asked::Press(area.id.clone(), Some(chosen)));
            }
        }
    }
}

fn send(ctx: &egui::Context, asked: Asked) {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Vec<Asked>>(asked_key())
            .push(asked);
    });
    ctx.request_repaint();
}

fn asked_key() -> egui::Id {
    egui::Id::unique("plugin-panel-asked")
}

fn size_key() -> egui::Id {
    egui::Id::unique("plugin-panel-size")
}
