//! Paints the toolbar's + and the ADD TO CANVAS menu it hangs: one row per
//! `quantick_workspace::canvas::WIDGETS` entry, its miniature, title and
//! line. What a row adds and whether it can is the canvas model's
//! (`add_menu`); a press is only recorded here, for the window to carry out
//! through `canvas.widget.add`.

use eframe::egui::{self, Align2, Rect, Sense, Stroke, vec2};
use egui_phosphor::regular as icons;
use quantick_appearance::chrome_widgets;
use quantick_appearance::scene::{Ink, Stroke as SceneStroke};
use quantick_control_handlers::canvas::add_act;
use quantick_workspace::canvas::{AddMenuRefusal, AddRow, WidgetSpec};

use crate::scene_painter::{self, boxed, premultiplied};
use crate::theme;
use crate::toolbar::DrawnControl;

pub(crate) const BUTTON_PX: f32 = chrome_widgets::ADD_BUTTON_PX;
const HEADING: &str = "ADD TO CANVAS";
const HOVER: &str = "Add to canvas";

/// The + and its menu: open or not, where the + stands, a row pressed this
/// frame, and every row as drawn, for the scene.
#[derive(Default)]
pub(crate) struct AddMenu {
    pub(crate) door: Option<Rect>,
    pub(crate) drawn: Vec<DrawnControl>,
    /// The launch hooks were read.
    #[cfg(any(feature = "scenario-harness", test))]
    pub(crate) hooked: bool,
}

/// The + itself: accent-filled with a dark + in Dark, white with a grey edge
/// and a black + in Light, lit while its menu is `open`; `tint`, when given,
/// takes the border (the workspace's colour).
pub(crate) fn button(ui: &mut egui::Ui, open: bool, tint: Option<Stroke>) -> egui::Response {
    let palette = theme::get(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(BUTTON_PX, BUTTON_PX), Sense::click());
    let tint = tint.map(|s| SceneStroke {
        width: s.width,
        ink: Ink::Rgba(premultiplied(s.color)),
    });
    let lit = response.hovered() || open;
    let prims =
        chrome_widgets::add_button(boxed(rect), ui.visuals().dark_mode, lit, tint, icons::PLUS);
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    response.on_hover_text(HOVER)
}

/// The menu under the + at `door`, its right edge on the door's; `rows` say
/// what each entry is and whether it can be added now, or why not. A press
/// outside, Esc or a row closes it.
pub(crate) fn hang(
    ctx: &egui::Context,
    rows: &[AddRow],
    menu: &mut AddMenu,
    session: &mut quantick_ui_model::UpdateSession<'_, quantick_ui_model::canvas_popovers::Model>,
) {
    menu.drawn.clear();
    let Some(door) = menu.door.filter(|_| session.state().projection().add_open) else {
        return;
    };
    let muted = theme::get(ctx).text_muted();
    let shown = egui::Area::new(egui::Id::new("add_widget_menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(door.right_bottom() + vec2(0.0, 4.0))
        .pivot(Align2::RIGHT_TOP)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(egui::Margin::symmetric(6.0, 8.0))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let font = egui::FontId::proportional(11.0);
                    ui.label(egui::RichText::new(HEADING).font(font).color(muted));
                    for (widget, ready) in rows {
                        if row(ui, widget, ready.as_ref().err(), menu) {
                            session.update(quantick_ui_model::canvas_popovers::Intent::Pick {
                                widget,
                                available: ready.is_ok(),
                            });
                        }
                    }
                });
        });
    let pressed = ctx.input(|input| input.pointer.any_click());
    let pointer = ctx.pointer_latest_pos().unwrap_or_default();
    let outside = !shown.response.contains_pointer() && !door.contains(pointer);
    let escape = ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    session.update(quantick_ui_model::canvas_popovers::Intent::DismissAdd {
        outside: pressed && outside,
        escaped: escape,
    });
}

/// One row: its miniature, title and line; greyed and inert, saying `why`
/// on hover, when it cannot be added now.
fn row(
    ui: &mut egui::Ui,
    widget: &'static WidgetSpec,
    why: Option<&AddMenuRefusal>,
    menu: &mut AddMenu,
) -> bool {
    let ready = why.is_none();
    let palette = theme::get(ui.ctx());
    let sense = Sense {
        click: ready,
        ..Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(
        vec2(chrome_widgets::ADD_MENU_PX, chrome_widgets::ADD_ROW_PX),
        sense,
    );
    let response = why
        .into_iter()
        .fold(response, |row, why| row.on_hover_text(why.to_string()));
    let prims = chrome_widgets::add_row(
        boxed(rect),
        icon(widget),
        widget.title,
        widget.line,
        ready,
        response.hovered(),
    );
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    let (capability, _) = add_act(widget);
    menu.drawn.push(DrawnControl {
        id: format!("add_widget.{}", widget.id),
        label: widget.title.to_owned(),
        rect,
        selected: false,
        capability: Some(capability),
        description: None,
    });
    ready && response.clicked()
}

/// The glyph a widget's miniature wears.
fn icon(widget: &WidgetSpec) -> &'static str {
    match widget.id {
        "timeframe-chart" => icons::CHART_BAR,
        "order-flow" => icons::WAVEFORM,
        "depth" => icons::STACK,
        "big_trades" => icons::CIRCLES_THREE,
        _ => icons::ARROWS_LEFT_RIGHT,
    }
}
