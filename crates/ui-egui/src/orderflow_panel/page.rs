//! Paints the order-flow panel's simple page. What its rows are and what a
//! press sends is [`quantick_ui_model::flow_page`]'s; this file reads the
//! pane into its facts, draws each row by its kind and hands back the acts.

use eframe::egui;
use quantick_ui_model::flow_page::{self, Act, Control, Facts, Picture, Reading, Row, Samples};

use crate::pane::ChartPane;
use crate::scene_painter::{self, flow_rect};
use crate::{panel_chrome, theme};

/// What the page reads of `pane`; `None` without an order-flow view.
pub(super) fn facts(
    pane: &ChartPane,
    style: &crate::style::ChartStyle,
    capabilities: quantick_stores::config::FeedCapabilities,
    lit_theme: bool,
) -> Option<Facts> {
    let view = pane.orderflow.as_ref()?;
    Some(Facts::read(Reading {
        tick_chart: pane.series.state.tick_membership().is_some(),
        header: pane.flow_header_state()?,
        glyph: &|toggle| pane.header_glyph(toggle, style, capabilities),
        look: view.look(),
        config: view.cached_config(),
        lights: lit_theme.then(|| view.settings_panel.lights_on()),
    }))
}

/// `picture` drawn inside `rect` by the chart's own painters.
fn paint(ui: &egui::Ui, samples: &Samples<'_>, picture: &Picture, rect: egui::Rect) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let &(look, config, lights) = samples;
    let surface = quantick_appearance::ChartSurface::pane(Some(picture.what.lit(lights)));
    let palette = theme::surface(ui.ctx(), surface);
    let (canvas, frame) = (palette.canvas(), flow_rect(rect));
    let looks = (look, config);
    let prims = (picture.what).prims(looks, frame, canvas.to_array(), &palette.resolved);
    let Some(prims) = prims else { return };
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 3.0, canvas);
    scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, &palette);
}

/// The page under the panel's title; a press on a row lands in `acts`.
pub(super) fn draw(ui: &mut egui::Ui, facts: &Facts, samples: &Samples<'_>, acts: &mut Vec<Act>) {
    let page = flow_page::page(facts);
    for block in &page.blocks {
        panel_chrome::caption(ui, block.title);
        // The block's large picture at its right, the rows in the room left of it.
        let room = egui::vec2(ui.available_width(), 0.0);
        let beside = egui::Layout::right_to_left(egui::Align::Min);
        ui.allocate_ui_with_layout(room, beside, |ui| {
            let pressed = |it: &&Picture| picture(ui, it, samples, flow_page::LAMP);
            acts.extend(block.aside.iter().filter(pressed).map(|it| it.act.clone()));
            ui.vertical(|ui| {
                for row in &block.rows {
                    ui.add_enabled_ui(row.off.is_none(), |ui| draw_row(ui, row, samples, acts));
                    if let Some(note) = row.note {
                        ui.small(note);
                    }
                }
            });
        });
    }
    ui.separator();
    ui.small(page.scope);
    panel_chrome::caption(ui, flow_page::MORE);
}

/// The row's label, and why it waits when it does.
fn label(ui: &mut egui::Ui, row: &Row) {
    ui.label(row.label);
    if let Some(why) = row.off {
        ui.small(why);
    }
}

fn draw_row(ui: &mut egui::Ui, row: &Row, samples: &Samples<'_>, acts: &mut Vec<Act>) {
    let right = egui::Layout::right_to_left(egui::Align::Center);
    let wrap = egui::Layout::left_to_right(egui::Align::TOP).with_main_wrap(true);
    match &row.control {
        Control::Switch { on, turns } => {
            ui.horizontal(|ui| {
                label(ui, row);
                if ui.with_layout(right, |ui| switch(ui, *on)).inner {
                    acts.push(turns.act(!*on));
                }
            });
        }
        Control::Size { side, scale } => {
            ui.horizontal(|ui| {
                label(ui, row);
                let mut value = *scale;
                let slider = egui::Slider::new(&mut value, flow_page::SIZES).suffix("×");
                if ui.with_layout(right, |ui| ui.add(slider)).inner.changed() {
                    acts.extend(flow_page::sized(*side, *scale, value));
                }
            });
        }
        Control::Pictures {
            pictures,
            per_row,
            current,
        } => {
            ui.horizontal(|ui| label(ui, row));
            let room = egui::vec2(ui.available_width(), flow_page::PICTURE[1]);
            let gap = ui.spacing().item_spacing.x;
            let width = ((room.x + gap) / f32::from(*per_row) - gap)
                .min(flow_page::PICTURE[0])
                .floor();
            ui.allocate_ui_with_layout(room, wrap, |ui| {
                for it in pictures {
                    if picture(ui, it, samples, [width, flow_page::PICTURE[1]]) {
                        acts.push(it.act.clone());
                    }
                }
            });
            if let Some(name) = current {
                ui.small(format!("Current: {name}"));
            }
        }
    }
}

/// One picture over its name, both in the accent colour when worn; answers whether it was clicked.
/// The name is a child of its own, wrapped and centred under the frame, so it never moves the row.
fn picture(ui: &mut egui::Ui, it: &Picture, from: &Samples<'_>, [w, h]: [f32; 2]) -> bool {
    let size = egui::vec2(w, h + flow_page::NAME + flow_page::CHOSEN_FRAME);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let frame = egui::Rect::from_min_size(rect.min, egui::vec2(w, h));
    paint(ui, from, it, frame);
    let quiet = ui.visuals().widgets.noninteractive;
    let accent = ui.visuals().selection.stroke.color;
    let chosen = egui::Stroke::new(flow_page::CHOSEN_FRAME, accent);
    let stroke = if it.worn { chosen } else { quiet.bg_stroke };
    let ink = [quiet.fg_stroke.color, accent][usize::from(it.worn)];
    (ui.painter()).rect_stroke(frame, 3.0, stroke, egui::StrokeKind::Outside);
    let name = egui::RichText::new(&it.label).small().color(ink);
    let words = egui::Label::new(name).wrap().selectable(false);
    let centred = egui::Layout::top_down(egui::Align::Center);
    let below = egui::UiBuilder::new().max_rect(rect.with_min_y(rect.bottom() - flow_page::NAME));
    ui.new_child(below.layout(centred)).add(words);
    response.on_hover_text(&it.label).clicked()
}

/// An on/off switch showing `on`; answers whether it was pressed.
fn switch(ui: &mut egui::Ui, on: bool) -> bool {
    let size = ui.spacing().interact_size.y * egui::vec2(1.8, 0.9);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, on);
        let visuals = ui.style().interact_selectable(&response, on);
        let radius = rect.height() / 2.0;
        (ui.painter()).rect_filled(rect, radius, visuals.bg_fill);
        let x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let knob = egui::pos2(x, rect.center().y);
        (ui.painter()).circle_filled(knob, radius * 0.75, visuals.fg_stroke.color);
    }
    response.clicked()
}
