//! The tape lane divider's pointer, and the rail a closed side leaves; the
//! decisions are [`quantick_orderflow::LaneDividerDrag`]'s.
use eframe::egui;
use quantick_chart::pane_bands::{lane_span, live_chip_rect};
use quantick_chart::pane_scene::flow_divider_prims;
use quantick_chart_interaction::{pane::Intent, pane_axis::AxisGesture};
use quantick_orderflow::{FoldRail, LaneFold, LaneSide, LiveLaneStyle};

use super::{ChartPane, LANE_HANDLE_HALF_WIDTH_PX};
use crate::canvas_layout as canvas;
use crate::scene_painter::{self, EguiRect as _, flow_rect};
use crate::theme;
use quantick_workspace::canvas::RailLook;

// One feel for both folds: the lane's numbers are the canvas pane's.
const _: () = assert!(quantick_orderflow::LANE_FOLD_RAIL_PX == canvas::COLLAPSED_PANE_WIDTH_PX);
const _: () = assert!(quantick_orderflow::LANE_FOLD_AT_PX == canvas::COLLAPSE_AT_PX);
const _: () = assert!(quantick_orderflow::LANE_FOLD_HIT_PX == canvas::COLLAPSED_HIT_PX);

fn span(chart: egui::Rect, offsets: (f32, f32)) -> egui::Rect {
    lane_span(flow_rect(chart), offsets).egui()
}

pub(super) fn lane(pane: &ChartPane) -> Option<&LiveLaneStyle> {
    Some(&pane.orderflow.as_ref()?.cached_config().live_lane)
}

fn rail(pane: &ChartPane, chart: egui::Rect) -> Option<FoldRail> {
    lane(pane)?.fold_rail(chart.width())
}

/// The rail this pane painted, for the scene: the side it closes and its rectangle.
pub(crate) fn painted_rail(pane: &ChartPane) -> Option<(LaneSide, egui::Rect)> {
    let chart = pane.frame.chart_rect?.egui();
    let rail = rail(pane, chart)?;
    Some((
        rail.side,
        span(chart, (rail.paint_from_px, rail.paint_to_px)),
    ))
}

/// The jump-to-live chip at the candles' end of their time strip: `None`
/// while following live.
pub(super) fn live_chip(pane: &ChartPane, history_strip: egui::Rect) -> Option<egui::Rect> {
    let away = !pane.model.viewport.follows_live();
    away.then(|| live_chip_rect(flow_rect(history_strip)).egui())
}

/// The tape's own jump-to-live chip at the live end of its time strip, the
/// candles' chip shape: `None` while the tape follows live, without a native
/// tape, or without a lane strip. Its click is the tape's double click.
pub(super) fn tape_live_chip(pane: &ChartPane) -> Option<egui::Rect> {
    let strip = pane.frame.lane_time_strip?;
    let held = pane.tape_modes().1 && !pane.orderflow.as_ref()?.tape_end().is_live();
    held.then(|| live_chip_rect(flow_rect(strip.egui())).egui())
}

/// Where the divider takes the pointer; `None` without a divider to move.
pub(super) fn lane_handle(pane: &ChartPane, chart: egui::Rect) -> Option<egui::Rect> {
    pane.frame.candles_right?;
    let hit = lane(pane)?.divider_hit(chart.width(), LANE_HANDLE_HALF_WIDTH_PX)?;
    let rect = span(chart, hit);
    // An open divider takes the hand up through the side headers `flow_pane_layout`
    // carved, clamped as they are, and never into the band; no row, no reach.
    let row_top = pane.frame.side_row.map_or(chart.top(), |row| row.top);
    Some(match rail(pane, chart) {
        Some(_) => rect,
        None => rect.with_min_y(row_top),
    })
}

/// Drag the divider to move it or close a side; click a rail to reopen at the
/// default width, drag it to reopen under the hand. Registered after the chart
/// body so it takes the drag that would pan.
pub(super) fn handle_lane_divider(pane: &mut ChartPane, ui: &egui::Ui, chart: egui::Rect) {
    let Some(rect) = lane_handle(pane, chart) else {
        return;
    };
    let closed = rail(pane, chart).map(|rail| rail.side);
    let sense = closed.map_or(egui::Sense::drag(), |_| egui::Sense::click_and_drag());
    let mut handle = ui.interact(rect, pane.interaction_id("lane_divider"), sense);
    if let Some(closed) = closed {
        handle = handle.on_hover_text(quantick_chart::pane_header::rail_hint(closed));
    }
    if handle.hovered() || handle.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let Some(tape) = pane.orderflow.as_mut() else {
        return;
    };
    if handle.drag_started() || !handle.dragged() {
        tape.release_lane_drag();
    }
    if handle.clicked() {
        tape.set_lane_fold(LaneFold::Open);
    }
    if handle.dragged() {
        // Drag left → a wider tape, at the expense of the candles.
        let (delta, width) = (handle.drag_delta().x, chart.width());
        let resize = Intent::Axis(AxisGesture::ResizeTape { delta, width });
        super::canvas_gestures::navigate(pane, resize);
    }
}

/// The bar between two open sides, from their headers to the chart's bottom, with
/// its grip, and its faint trace through the indicator panes below.
pub(super) fn paint_flow_divider(
    pane: &ChartPane,
    ui: &egui::Ui,
    top: f32,
    shown: Option<quantick_orderflow::LaneView>,
) {
    let (Some(chart), Some(area)) = (pane.frame.chart_rect, pane.frame.area) else {
        return;
    };
    let trace_bottom = pane
        .frame
        .cached_bands()
        .get(1..)
        .and_then(<[_]>::last)
        .map(|last| last.rect.max.y);
    let prims = flow_divider_prims(
        shown,
        (area.left, area.right),
        pane.frame.lane_divider_x,
        top,
        chart.bottom,
        trace_bottom,
    );
    if !prims.is_empty() {
        let palette = theme::get(ui.ctx());
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    }
}

/// A closed side's rail over what the side drew, as the canvas rail looks.
pub(super) fn paint_lane_rail(pane: &ChartPane, painter: &egui::Painter, chart: egui::Rect) {
    let Some(rail) = rail(pane, chart) else {
        return;
    };
    let paint = span(chart, (rail.paint_from_px, rail.paint_to_px));
    let hit = span(chart, (rail.hit_from_px, rail.hit_to_px));
    let look = RailLook::between(false, rail.side == LaneSide::Trail, 1);
    paint_rail(painter, paint, look, rail_hot(painter, &[hit]));
}

/// Whether a rail lights by the workspace's rule, hovered only where `painter`'s layer is on top.
pub(crate) fn rail_hot(painter: &egui::Painter, hits: &[egui::Rect]) -> bool {
    let (ctx, layer) = (painter.ctx(), painter.layer_id());
    let on = |at: Option<egui::Pos2>| at.is_some_and(|at| hits.iter().any(|hit| hit.contains(at)));
    let (hover, press) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.press_origin()));
    let top = hover.and_then(|at| ctx.layer_id_at(at)) == Some(layer);
    quantick_workspace::canvas::rail_lit(on(hover) && top, on(press), ctx.dragged_id().is_some())
}

/// A folded side's rail: the workspace's marks for `look`, lit while `hot`.
pub(crate) fn paint_rail(
    painter: &egui::Painter,
    rail: egui::Rect,
    look: quantick_workspace::canvas::RailLook,
    hot: bool,
) {
    let palette = crate::theme::get(painter.ctx());
    let rect = crate::floating_panes::model_rect(rail);
    let prims = quantick_ui_model::canvas_chrome_scene::rail(rect, look, hot);
    crate::scene_painter::paint(painter, egui::Pos2::ZERO, &prims, &palette);
}
