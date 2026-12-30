//! The tape lane divider's pointer, and the rail a closed side leaves; the
//! decisions are [`quantick_orderflow::LaneDividerDrag`]'s.
use eframe::egui;
use quantick_chart::pane_bands::{lane_span, live_chip_rect};
use quantick_chart::pane_scene::flow_divider_prims;
use quantick_chart_interaction::{pane::Intent, pane_axis::AxisGesture};
use quantick_orderflow::{FoldRail, LaneFold, LaneSide, LiveLaneStyle};

use super::{ChartPane, LANE_HANDLE_HALF_WIDTH_PX, canvas_split::find_split};
use crate::canvas_layout as canvas;
use crate::floating_panes::{model_rect, screen_rect};
use crate::scene_painter::{self, EguiRect as _, boxed, flow_rect};
use crate::theme;
use quantick_workspace::canvas::{Beside, Rail, RailHolds, RailStand};

// One feel for both folds: the lane's numbers are the canvas pane's.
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

/// The handle this pane painted, for the scene: the side it opens and its rectangle.
pub(crate) fn painted_rail(pane: &ChartPane) -> Option<(LaneSide, egui::Rect)> {
    let chart = pane.frame.chart_rect?.egui();
    let side = rail(pane, chart)?.side;
    let stand = stand(pane, chart, side);
    Some((side, screen_rect(stand.rail.handle(stand.area, false).rect)))
}

/// Where the handle of the closed `side` stands: on the seam between the tape
/// and its prices, or flush against the pane's left edge.
fn stand(pane: &ChartPane, chart: egui::Rect, side: LaneSide) -> RailStand {
    let holds = RailHolds {
        charts: 1,
        flow: false,
    };
    let mut rail = Rail::at_edge(model_rect(chart), side == LaneSide::Tape, holds);
    rail.reach[1] = true;
    let area = pane.frame.area.map_or(chart, |area| area.egui());
    let area = area.with_min_y(chart.top()).with_max_y(chart.bottom());
    rail.stand(model_rect(area), &Beside::default())
}

/// The jump-to-live chip at the candles' end of their time strip: `None`
/// while following live.
pub(super) fn live_chip(pane: &ChartPane, history_strip: egui::Rect) -> Option<egui::Rect> {
    let away = !pane.model.viewport.follows_live();
    away.then(|| live_chip_rect(pane.frame.time_text(flow_rect(history_strip))).egui())
}

/// The tape's own jump-to-live chip at the live end of its time strip, the
/// candles' chip shape: `None` while the tape follows live, without a native
/// tape, or without a lane strip. Its click is the tape's double click.
pub(super) fn tape_live_chip(pane: &ChartPane) -> Option<egui::Rect> {
    let strip = held_tape_strip(pane)?;
    Some(live_chip_rect(pane.frame.time_text(flow_rect(strip))).egui())
}

/// The tape's time strip, while its jump-to-live chip stands in it.
pub(super) fn held_tape_strip(pane: &ChartPane) -> Option<egui::Rect> {
    let strip = pane.frame.lane_time_strip?.egui();
    let held = pane.tape_modes().1 && !pane.orderflow.as_ref()?.tape_end().is_live();
    held.then_some(strip)
}

/// The painted handle of the closed `side`, as pressed.
fn shut_handle(pane: &ChartPane, chart: egui::Rect, side: LaneSide) -> egui::Rect {
    let stand = stand(pane, chart, side);
    screen_rect(stand.rail.handle(stand.area, true).rect)
}

/// Where the divider takes the pointer; `None` without a divider to move.
pub(super) fn lane_handle(
    pane: &ChartPane,
    chart: egui::Rect,
    ctx: &egui::Context,
) -> Option<egui::Rect> {
    let hit = lane(pane)?.divider_hit(chart.width(), LANE_HANDLE_HALF_WIDTH_PX)?;
    let rect = span(chart, hit);
    // An open divider takes the hand up through the side headers `flow_pane_layout`
    // carved, clamped as they are, and never into the band; no row, no reach.
    let row_top = pane.frame.side_row.map_or(chart.top(), |row| row.top);
    Some(match rail(pane, chart) {
        Some(shut) => {
            let handle = shut_handle(pane, chart, shut.side);
            // Beside a split the painted handle alone is the side's: the rest is the chart's.
            match find_split(ctx, |r| r.rect.intersects(handle)) {
                Some(_) => handle,
                None => rect.union(handle),
            }
        }
        // Down over the time strip, whose two halves meet under the line.
        None => {
            let foot = pane
                .frame
                .plot_area
                .map_or(rect.bottom(), |area| area.bottom);
            rect.with_min_y(row_top).with_max_y(foot)
        }
    })
}

/// Drag the divider to move it or close a side; click a rail to reopen at the
/// default width, drag it to reopen under the hand. Registered after the chart
/// body so it takes the drag that would pan.
pub(crate) fn lane_divider(pane: &mut ChartPane, ui: &egui::Ui, chart: egui::Rect, top: bool) {
    let Some(rect) = lane_handle(pane, chart, ui.ctx()) else {
        return;
    };
    let shut = rail(pane, chart);
    // A handle on a split is grabbed alone, by the `top` call, if the drag began on it.
    let from = ui.input(|input| input.pointer.press_origin());
    let split = shut.and_then(|shut| {
        let handle = shut_handle(pane, chart, shut.side);
        let ours = from.is_none_or(|from| handle.contains(from));
        find_split(ui.ctx(), |r| ours && r.rect.intersects(handle))
    });
    if split.is_some() != top {
        return;
    }
    let closed = shut.map(|rail| rail.side);
    let edge_x = shut.map(|rail| chart.left() + rail.edge_px);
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
        // Off a handle on a split, a drag away from where the side opens is the split's.
        if let (Some(split), Some(from), Some(now)) = (split, from, handle.interact_pointer_pos())
            && (now.x > from.x) != (closed == Some(LaneSide::Trail))
        {
            ui.ctx().set_dragged_id(split);
            return;
        }
        // Drag left → a wider tape, at the expense of the candles. A closed
        // side opens under the pointer, wherever on its handle it was pressed.
        let (width, now) = (chart.width(), handle.interact_pointer_pos());
        let delta = match (edge_x.filter(|_| handle.drag_started()), now) {
            (Some(edge), Some(now)) => now.x - edge,
            _ => handle.drag_delta().x,
        };
        let resize = Intent::Axis(AxisGesture::ResizeTape { delta, width });
        pane.core.navigate(resize);
    }
}

/// The bar between two open sides, from their headers to the tape's foot, with
/// its grip.
pub(super) fn paint_flow_divider(
    pane: &ChartPane,
    ui: &egui::Ui,
    top: f32,
    shown: Option<quantick_orderflow::LaneView>,
) {
    let (Some(chart), Some(area)) = (pane.frame.chart_rect, pane.frame.area) else {
        return;
    };
    let prims = flow_divider_prims(
        shown,
        (area.left, area.right),
        pane.frame.lane_divider_x,
        top,
        chart.bottom.max(pane.frame.sides.tape_bottom),
    );
    if !prims.is_empty() {
        let palette = pane.palette(ui.ctx());
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    }
}

/// A closed side's handle over what the side drew, as a folded chart's looks.
pub(super) fn paint_lane_rail(pane: &ChartPane, painter: &egui::Painter, chart: egui::Rect) {
    let Some(rail) = rail(pane, chart) else {
        return;
    };
    let hit = span(chart, (rail.hit_from_px, rail.hit_to_px));
    // A folded chart's handle on the same edge takes part of this press area.
    let id = pane.interaction_id("lane_divider");
    let mine = (painter.ctx().read_response(id)).is_none_or(|r| r.hovered() || r.dragged());
    let lit = mine && rail_hot(painter, &[hit]);
    let stand = stand(pane, chart, rail.side);
    paint_rail(painter, &stand, lit);
}

/// Whether a rail lights by the workspace's rule, hovered only where `painter`'s layer is on top.
pub(crate) fn rail_hot(painter: &egui::Painter, hits: &[egui::Rect]) -> bool {
    let (ctx, layer) = (painter.ctx(), painter.layer_id());
    let on = |at: Option<egui::Pos2>| at.is_some_and(|at| hits.iter().any(|hit| hit.contains(at)));
    let (hover, press) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.press_origin()));
    let top = hover.and_then(|at| ctx.layer_id_at(at)) == Some(layer);
    quantick_workspace::canvas::rail_lit(on(hover) && top, on(press), ctx.dragged_id().is_some())
}

/// A folded side's handle, over the panes, and its line on the canvas's edge:
/// where the handle lies.
pub(crate) fn paint_rail(painter: &egui::Painter, stand: &RailStand, lit: bool) -> egui::Rect {
    use quantick_appearance::Token;
    use quantick_ui_model::canvas_chrome_scene::{fold_handle, surface_fill};
    let handle = stand.rail.handle(stand.area, lit);
    let line = (stand.line).map(|at| surface_fill(boxed(screen_rect(at)), Token::Border.into()));
    let prims = line.into_iter().chain(fold_handle(handle, stand.on_flow));
    let (prims, palette): (Vec<_>, _) = (prims.collect(), theme::get(painter.ctx()));
    scene_painter::paint(painter, egui::Pos2::ZERO, &prims, &palette);
    screen_rect(handle.rect)
}
