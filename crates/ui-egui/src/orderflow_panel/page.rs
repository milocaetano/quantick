//! Paints the order-flow panel's simple page. What its rows are and what a
//! press sends is [`quantick_ui_model::flow_page`]'s; this file reads the
//! pane into its facts, draws each row by its kind and hands back the acts.

use eframe::egui;
use quantick_chart::flow_scene::bubble::bubble_colors;
use quantick_chart::flow_scene::heatmap::palette_of;
use quantick_chart::flow_scene::style_sample::{tape_sample, trail_sample};
use quantick_chart::pane_header::LayerToggle;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::{
    HeatmapConfig, LaneSide, MAX_BUBBLE_DISPLAY_SCALE, MIN_BUBBLE_DISPLAY_SCALE,
};
use quantick_stores::bubble_look::BubbleLook;
use quantick_ui_model::flow_page::{self, Act, Control, Facts, Layer, Look, Row, SideFacts};

use crate::pane::ChartPane;
use crate::scene_painter::{self, flow_rect};
use crate::{panel_chrome, theme};

/// A style picture, and the line of its name under it.
const PICTURE: egui::Vec2 = egui::vec2(86.0, 44.0);
const PICTURE_NAME_HEIGHT: f32 = 16.0;
/// The Trail's style when it wears no look of its own.
const PLAIN_TRAIL: &str = "Blue and amber";

/// What the page reads of `pane`; `None` without an order-flow view.
pub(super) fn facts(
    pane: &ChartPane,
    style: &crate::style::ChartStyle,
    capabilities: quantick_stores::config::FeedCapabilities,
) -> Option<Facts> {
    let view = pane.orderflow.as_ref()?;
    let header = pane.flow_header_state()?;
    let layer = |toggle| {
        let glyph = pane.header_glyph(toggle, style, capabilities);
        Layer {
            on: glyph.on,
            blocked: glyph.blocked.is_some(),
        }
    };
    let (look, tick) = (view.look(), view.cached_config().volume_dots.tick_bubbles);
    let worn_tick = look.tick_preset_worn(tick);
    let offered = |name: &String| look.asset().is_none_or(|asset| asset.offers(name));
    let spheres = look.tick_presets().into_iter().filter_map(|name| {
        let worn = worn_tick.as_ref() == Some(&name);
        (worn || offered(&name)).then_some(Look {
            name: Some(name),
            worn,
        })
    });
    let plain = Look {
        name: None,
        worn: tick.is_none(),
    };
    let tape_looks = look.offered_looks().into_iter().map(|preset| Look {
        worn: preset.name == look.look_name(),
        name: Some(preset.name.clone()),
    });
    Some(Facts {
        tick_chart: pane.series.state.tick_membership().is_some(),
        view: header.view,
        tape: SideFacts {
            bubbles: layer(LayerToggle::TapeBubbles),
            l2: layer(LayerToggle::TapeHeatmap),
            size: header.tape_sample,
            looks: tape_looks.collect(),
            look_worn: look.look_name().to_owned(),
        },
        trail: SideFacts {
            bubbles: layer(LayerToggle::Bubbles),
            l2: layer(LayerToggle::Heatmap),
            size: header.candle_sample,
            looks: std::iter::once(plain).chain(spheres).collect(),
            look_worn: worn_tick.unwrap_or_default(),
        },
        saved_for: (look.asset())
            .filter(|asset| asset.saves_changes())
            .map(|asset| asset.key().to_owned()),
    })
}

/// What a style's picture is drawn from.
pub(super) struct Samples<'a> {
    pub look: &'a BubbleLook,
    pub config: &'a HeatmapConfig,
    pub lights: bool,
}

impl Samples<'_> {
    /// `side`'s style `name` drawn inside `rect` by the chart's own painters.
    fn paint(&self, ui: &egui::Ui, side: LaneSide, name: Option<&str>, rect: egui::Rect) {
        let surface = quantick_appearance::ChartSurface::pane(Some(self.lights));
        let palette = theme::surface(ui.ctx(), surface);
        let canvas = palette.canvas();
        let preset = name.and_then(|name| self.look.presets().get(name));
        let prims = match (side, preset) {
            (LaneSide::Tape, Some(preset)) => {
                let mut config = self.config.clone();
                preset.apply_to(&mut config);
                let mut style =
                    OrderflowRenderStyle::from_config(&config, canvas.to_array()).sanitized();
                style.resolve_palette(config.palette, &palette.resolved.orderflow);
                let colors = bubble_colors(&palette_of(&style), &style.bubbles);
                tape_sample(flow_rect(rect), &style.bubbles, &colors)
            }
            (LaneSide::Tape, None) => return,
            (LaneSide::Trail, preset) => {
                let tick = preset.and_then(|preset| preset.tick_bubbles);
                let look = tick.map(|tick| (tick, self.config.palette));
                trail_sample(flow_rect(rect), look, canvas.to_array(), &palette.resolved)
            }
        };
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 3.0, canvas);
        scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, &palette);
    }
}

/// The page under the panel's title; a press on a row lands in `acts`.
pub(super) fn draw(ui: &mut egui::Ui, facts: &Facts, samples: &Samples<'_>, acts: &mut Vec<Act>) {
    let page = flow_page::page(facts);
    for block in &page.blocks {
        panel_chrome::caption(ui, block.title);
        for row in &block.rows {
            ui.add_enabled_ui(row.off.is_none(), |ui| draw_row(ui, row, samples, acts));
            if let Some(note) = row.note {
                ui.small(note);
            }
        }
    }
    ui.separator();
    ui.small(page.scope);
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
    match &row.control {
        Control::Switch { on, turns } => {
            ui.horizontal(|ui| {
                label(ui, row);
                let mut value = *on;
                if ui.with_layout(right, |ui| switch(ui, &mut value)).inner {
                    acts.push(turns.act(value));
                }
            });
        }
        Control::Size { side, scale } => {
            ui.horizontal(|ui| {
                label(ui, row);
                let mut value = *scale;
                let range = MIN_BUBBLE_DISPLAY_SCALE..=MAX_BUBBLE_DISPLAY_SCALE;
                let slider = egui::Slider::new(&mut value, range)
                    .step_by(f64::from(flow_page::SIZE_STEP))
                    .suffix("×");
                if ui.with_layout(right, |ui| ui.add(slider)).inner.changed() {
                    acts.push(Act::Size(*side, value));
                }
            });
        }
        Control::Looks {
            side,
            looks,
            current,
        } => {
            ui.horizontal(|ui| label(ui, row));
            ui.horizontal_wrapped(|ui| {
                for look in looks {
                    if picture(ui, *side, look, samples) {
                        acts.push(Act::Look(*side, look.name.clone()));
                    }
                }
            });
            if let Some(name) = current {
                ui.small(format!("Current: {name}"));
            }
        }
    }
}

/// One style's picture over its name; answers whether it was clicked.
fn picture(ui: &mut egui::Ui, side: LaneSide, look: &Look, samples: &Samples<'_>) -> bool {
    let size = PICTURE + egui::vec2(0.0, PICTURE_NAME_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let frame = egui::Rect::from_min_size(rect.min, PICTURE);
    let name = look.name.as_deref();
    samples.paint(ui, side, name, frame);
    let visuals = ui.visuals();
    let stroke = if look.worn {
        visuals.selection.stroke
    } else {
        visuals.widgets.noninteractive.bg_stroke
    };
    let ink = ui
        .style()
        .interact_selectable(&response, look.worn)
        .text_color();
    (ui.painter()).rect_stroke(frame, 3.0, stroke, egui::StrokeKind::Inside);
    let words = egui::RichText::new(name.unwrap_or(PLAIN_TRAIL))
        .small()
        .color(ink);
    let words = egui::Label::new(words).truncate().selectable(false);
    ui.put(rect.with_min_y(frame.bottom()), words);
    response
        .on_hover_text(name.unwrap_or(PLAIN_TRAIL))
        .clicked()
}

/// An on/off switch; answers whether it was flipped.
fn switch(ui: &mut egui::Ui, on: &mut bool) -> bool {
    let size = ui.spacing().interact_size.y * egui::vec2(1.8, 0.9);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let visuals = ui.style().interact_selectable(&response, *on);
        let radius = rect.height() / 2.0;
        (ui.painter()).rect_filled(rect, radius, visuals.bg_fill);
        let x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let knob = egui::pos2(x, rect.center().y);
        (ui.painter()).circle_filled(knob, radius * 0.75, visuals.fg_stroke.color);
    }
    response.clicked()
}
