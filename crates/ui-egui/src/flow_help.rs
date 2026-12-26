//! Paints the popup under the order-flow band's `?`. Its rows and pictures are
//! `quantick_chart`'s; whether it is open is the tab's order-flow panel's.

use eframe::egui;
use quantick_chart::flow_scene::mark_swatch::{SWATCH_PX, mark_swatch};
use quantick_chart::flow_words::marks::{MarkRow, mark_rows};
use quantick_chart::pane_header::HeaderControl;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_workspace::orderflow_panel::{HELP_NAME, PanelControl};

use crate::pane::ChartPane;
use crate::{panel_chrome, popup, scene_painter, theme};

const WIDTH_PX: f32 = 300.0;
/// The gap from a picture to its words, and between two rows.
const WORDS_GAP_PX: f32 = 10.0;
const ROW_GAP_PX: f32 = 5.0;
/// The room kept between the popup and the window's bottom edge.
const EDGE_PX: f32 = 24.0;
/// How strongly a mark that is off reads.
const OFF_OPACITY: f32 = 0.65;

/// The popup of `pane`, while it is open, under its painted key. Answers
/// whether Esc or a press outside it and its key closes it.
pub(crate) fn show(ui: &egui::Ui, pane: &ChartPane) -> bool {
    let key = HeaderControl::Settings(PanelControl::Help);
    let painted = pane.frame.header_controls.iter();
    let Some(&(_, door)) = painted.clone().find(|(control, _)| *control == key) else {
        return false;
    };
    let Some(view) = (pane.orderflow.as_ref()).filter(|view| view.settings_panel.help_open())
    else {
        return false;
    };
    let ctx = ui.ctx();
    let palette = pane.palette(ctx);
    let style = OrderflowRenderStyle::with_appearance(
        view.cached_config(),
        palette.canvas().to_array(),
        &palette.resolved.orderflow,
    );
    let frame = view.published().frame.as_deref();
    let multiple = frame.map_or(1, |frame| frame.projection.effective_grouping.multiple);
    let flow = view.flow_execution_replaces_history();
    let id = egui::Id::unique(("flow_help", pane.id));
    let shown = egui::Popup::new(id, ctx.clone(), door, ui.layer_id())
        .open(true)
        .align(egui::RectAlign::BOTTOM_END)
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .width(WIDTH_PX)
        .accessible_name(HELP_NAME)
        .show(|ui| {
            let room = (ctx.content_rect().bottom() - door.bottom() - EDGE_PX).max(0.0);
            // An area offers only its default height; the window has more.
            ui.set_max_height(room);
            egui::ScrollArea::vertical()
                .max_height(room)
                .show(ui, |ui| {
                    ui.set_width(WIDTH_PX);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for (caption, rows) in mark_rows(&style, flow, multiple) {
                        panel_chrome::caption(ui, caption);
                        ui.add_space(ROW_GAP_PX);
                        for row in &rows {
                            draw_row(ui, row, &style, &palette);
                            ui.add_space(ROW_GAP_PX);
                        }
                    }
                });
        });
    let Some(shown) = shown else { return false };
    let layer = shown.response.layer_id;
    popup::dismissed(ctx, layer, |at| {
        door.contains(at) || ctx.layer_id_at(at) == Some(layer)
    }) || popup::take_escape(ctx, layer.id)
}

fn draw_row(
    ui: &mut egui::Ui,
    row: &MarkRow,
    style: &OrderflowRenderStyle,
    palette: &theme::Palette,
) {
    ui.scope(|ui| {
        if !row.on {
            ui.multiply_opacity(OFF_OPACITY);
        }
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = WORDS_GAP_PX;
            let (rect, _) = ui.allocate_exact_size(SWATCH_PX.into(), egui::Sense::hover());
            let prims = mark_swatch(row.mark, scene_painter::flow_rect(rect), style);
            let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
            scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, palette);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(row.name);
                    if !row.on {
                        ui.small("off");
                    }
                });
                ui.small(&row.says);
            });
        });
    });
}
