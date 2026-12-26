//! The side columns' hand: "+ columns" and its list, and the close mark a
//! pointed column shows. What stands where is `quantick_chart::side_columns`'.
use eframe::egui;
use quantick_chart::side_columns::{
    self, ColumnPlace, ColumnRow, ColumnRowInputs, close_mark, column_row,
};
use quantick_chart_interaction::pane::MenuIntent;
use quantick_layers::ChartLayer;
use quantick_sources::config::FeedCapabilities;
use quantick_ui_model::pane_menu::column_entries;

use super::draw_frame::DrawFrame;
use super::{ChartPane, PaneChrome};
use crate::scene_painter::{EguiRect as _, FontMeasure, flow_rect, paint as paint_prims};
use crate::theme;

/// What of the columns the pointer is over this frame.
#[derive(Default)]
pub struct Hover {
    door: bool,
    /// The pointed column's layer, and whether the pointer is on its close mark.
    column: Option<(ChartLayer, bool)>,
}

/// The columns in this frame's strip and their words in what the last price
/// leaves of the time row. A source that fills no column offers none.
pub(super) fn lay_out(
    pane: &ChartPane,
    frame: &DrawFrame<'_>,
    capabilities: FeedCapabilities,
) -> (Vec<ColumnPlace>, Option<ColumnRow>) {
    let shown = pane.core.shown_columns(capabilities);
    let strip = frame.areas.live_strip.map(flow_rect);
    let places = strip.map_or_else(Vec::new, |strip| side_columns::places(strip, shown));
    let read = pane.layer_read();
    let offered = pane.orderflow.is_some()
        && !pane.tape_modes().0
        && (side_columns::COLUMNS.iter())
            .any(|column| read.blocked(column.layer, capabilities).is_none());
    let time = pane.frame.time_strip.filter(|_| offered);
    let row = time.and_then(|time| {
        let time = time.egui();
        let inputs = ColumnRowInputs {
            strip: pane.frame.time_text(time),
            candles_right: pane.frame.candles_right.unwrap_or(time.right()),
            places: &places,
            chip: pane.shown_live_chip().map(flow_rect),
        };
        let ctx = frame.painter.ctx();
        column_row(&inputs, &FontMeasure(ctx, &theme::axes(ctx)))
    });
    (places, row)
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
        // The columns move the door as they come and go; the list stays put.
        if !egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&door)) {
            pane.frame.column_list = door.rect;
        }
        crate::menus::from_door(&door, pane.frame.column_list, |ui| {
            super::axes_and_panes::axis_menu(pane, ui, &entries, chrome);
        });
    }
    let pointed = |place: &ColumnPlace| ui.rect_contains_pointer(place.rect.egui());
    let Some(&ColumnPlace { column, rect }) =
        pane.frame.column_places.iter().find(|place| pointed(place))
    else {
        return;
    };
    let Some(mark) = close_mark(rect) else {
        return;
    };
    let mark = ui
        .interact(
            mark.egui(),
            pane.interaction_id("side_column_close"),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("hide {}", column.name));
    if mark.hovered() {
        pane.hover_pos = None;
    }
    pane.frame.column_hover.column = Some((column.layer, mark.hovered()));
    if mark.clicked() {
        let hide = MenuIntent::SetLayerVisible {
            layer: column.layer,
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
    let Some((layer, on_mark)) = frame.column_hover.column else {
        return;
    };
    let place = (frame.column_places.iter()).find(|place| place.column.layer == layer);
    if let Some(mark) = place.and_then(|place| close_mark(place.rect)) {
        let prims = side_columns::close_mark_prims(mark, on_mark);
        paint_prims(painter, egui::Pos2::ZERO, &prims, &axes);
    }
}
