//! The side columns' hand: "+ columns" and its list, and the close mark a
//! pointed column shows. What stands where is `quantick_chart::side_columns`'.
use eframe::egui;
use quantick_chart::side_columns::{self, ColumnRowInputs, close_mark, column_row};
use quantick_chart_interaction::pane::MenuIntent;
use quantick_sources::config::FeedCapabilities;
use quantick_ui_model::pane_menu::column_entries;

use super::{ChartPane, PaneChrome};
use crate::scene_painter::{EguiRect as _, FontMeasure, flow_rect, paint as paint_prims};
use crate::theme;

/// What of the columns the pointer is over this frame.
#[derive(Default)]
pub struct Hover {
    door: bool,
    /// The pointed column, and whether the pointer is on its close mark.
    column: Option<(usize, bool)>,
}

/// Stand the columns in `strip` and lay their words out in the time row. A
/// pane without candles beside its tape, or a source that fills no column,
/// offers none.
pub(super) fn lay_out(
    pane: &mut ChartPane,
    strip: Option<egui::Rect>,
    ctx: &egui::Context,
    capabilities: FeedCapabilities,
) {
    let shown = pane.core.shown_columns(capabilities);
    let places = strip.map(|strip| side_columns::places(flow_rect(strip), shown));
    pane.frame.column_places = places.unwrap_or_default();
    let read = pane.layer_read();
    let offered = pane.orderflow.is_some()
        && !pane.tape_modes().0
        && (side_columns::COLUMNS.iter())
            .any(|column| read.blocked(column.layer, capabilities).is_none());
    let time = pane.frame.time_strip.filter(|_| offered);
    pane.frame.column_row = time.and_then(|time| {
        let time = time.egui();
        let inputs = ColumnRowInputs {
            strip: flow_rect(time),
            candles_right: pane.frame.candles_right.unwrap_or(time.right()),
            places: &pane.frame.column_places,
            chip: pane.shown_live_chip().map(flow_rect),
        };
        column_row(&inputs, &FontMeasure(ctx, &theme::axes(ctx)))
    });
}

/// The door's click and list, and the close mark, on what the last draw
/// stood. Registered after the time strip and the chart body, so a click
/// here is never a zoom or a pan.
pub(super) fn handle(pane: &mut ChartPane, ui: &egui::Ui, chrome: &mut PaneChrome<'_>) {
    pane.frame.column_hover = Hover::default();
    if let Some(row) = pane.frame.column_row.as_ref().map(|row| row.door) {
        let id = pane.interaction_id("side_columns");
        let door = ui
            .interact(row.egui(), id, egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        pane.frame.column_hover.door = door.hovered();
        if door.hovered() {
            pane.hover_pos = None;
        }
        let entries = column_entries(
            &pane.layer_read(),
            chrome.capabilities,
            chrome.style,
            &pane.frame.column_places,
        )
        .unwrap_or_default();
        crate::menus::from_door(&door, |ui| {
            super::axes_and_panes::axis_menu(pane, ui, &entries, chrome);
        });
    }
    let pointed = |place: &side_columns::ColumnPlace| ui.rect_contains_pointer(place.rect.egui());
    let Some(index) = pane.frame.column_places.iter().position(pointed) else {
        return;
    };
    let place = pane.frame.column_places[index];
    let mark = ui
        .interact(
            close_mark(place.rect).egui(),
            pane.interaction_id("side_column_close"),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("hide {}", place.column.name));
    if mark.hovered() {
        pane.hover_pos = None;
    }
    pane.frame.column_hover.column = Some((index, mark.hovered()));
    if mark.clicked() {
        let hide = MenuIntent::SetLayerVisible {
            layer: place.column.layer,
            visible: false,
        };
        pane.apply_menu_intent(hide, chrome);
    }
}

/// The row's words and the pointed column's close mark.
pub(super) fn paint(pane: &ChartPane, painter: &egui::Painter) {
    let (axes, frame) = (theme::axes(painter.ctx()), &pane.frame);
    if let Some(row) = &frame.column_row {
        let prims = side_columns::row_prims(row, frame.column_hover.door, &axes.resolved);
        paint_prims(painter, egui::Pos2::ZERO, &prims, &axes);
    }
    let pointed = frame.column_hover.column;
    let place = pointed.and_then(|(index, on)| Some((frame.column_places.get(index)?, on)));
    if let Some((place, on_mark)) = place {
        let prims = side_columns::close_mark_prims(close_mark(place.rect), on_mark);
        let palette = theme::get(painter.ctx());
        paint_prims(painter, egui::Pos2::ZERO, &prims, &palette);
    }
}
