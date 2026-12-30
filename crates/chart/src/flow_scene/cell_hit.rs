//! The L2 heat cell under the cursor: the topmost cell the depth layers paint at a point, read
//! through the same [`ProjectedLayout`] and render context they paint with, so the cursor never
//! reports a cell the painter put elsewhere. Lookup is O(visible cells), only for a cursor
//! snapshot.

use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::projection::{CellHitContext, HeldHeat, current_book_preview};
use quantick_orderflow::{FlowCellHit, HeatmapCell, HeatmapConfig};

use super::context::RenderContext;
use crate::flow_geometry::{FlowRect, ProjectedLayout};

/// Where the cursor asks: the frame's layout over the chart and the point, in window points.
#[derive(Clone, Copy)]
pub struct CellProbe<'a> {
    pub layout: ProjectedLayout<'a>,
    pub position: (f32, f32),
    /// The `(low, high)` price axis the frame's book was painted on
    /// ([`ProjectedLayout::on_frame`]); `None` reads it where it was projected.
    pub axis: Option<(f64, f64)>,
}

/// The topmost displayed heat cell of `frame` under the probe. Left of the lane divider the
/// candles' depth switch decides whether there is one, right of it the lane's. `held` is the book
/// beside a tape held in the past and that tape's end; it is asked only in the lane, once the
/// gate passed, because placing it fills a cache.
pub fn flow_cell_at(
    probe: CellProbe<'_>,
    config: &HeatmapConfig,
    frame: &VisibleOrderflow,
    held: impl FnOnce() -> Option<(HeldHeat, Option<i64>)>,
) -> Option<FlowCellHit> {
    let CellProbe {
        layout,
        position,
        axis,
    } = probe;
    let in_lane = layout
        .lane_left_x()
        .is_some_and(|divider| position.0 >= divider);
    let layer_visible = if in_lane {
        config.lane_depth_drawn()
    } else {
        config.depth_visible()
    };
    let (layout, area) = if in_lane {
        let tape = layout.on_tape_side();
        (tape, tape.lane_rect())
    } else {
        (layout, layout.trail_half())
    };
    if !layer_visible || !contains(area, position) {
        return None;
    }

    let style = OrderflowRenderStyle::from_config(config, [0, 0, 0, 0]);
    // Over a held tape the cursor reads the book painted there.
    let held = if in_lane { held() } else { None };
    let (projection, layout) = match &held {
        Some((heat, _)) => (&heat.projection, layout.on_held(heat, axis)),
        None => (&frame.projection, layout.on_frame(frame, axis)),
    };
    let layout = RenderContext::new(projection, layout, &style).layout;
    let preview = |cell: &HeatmapCell| {
        current_book_preview(cell, config.live_lane.forward_book_preview)
            && contains(layout.current_book_preview_rect(cell.y0, cell.y1), position)
    };
    // A band shows at most a pixel past its bar's slot.
    let near = |(x0, x1): (f64, f64)| {
        in_lane || layout.x(x0) - 1.0 <= position.0 && position.0 <= layout.x(x1) + 1.0
    };
    let cell = projection.heat_cells_of(near).rev().find(|cell| {
        contains(
            layout.heat_cell_rect(cell, style.min_cell_height, true),
            position,
        ) || preview(cell)
    })?;
    // A held band is placed on its read's clock: it reads its slots where
    // the painter's transform puts it ([`MarketTransform::cell`]).
    let moved = held.as_ref().and_then(|_| layout.transform.cell(&cell));
    let cell = moved.as_deref().unwrap_or(&cell);

    FlowCellHit::from_cell(
        cell,
        projection.effective_grouping.bucket_width,
        CellHitContext {
            first_bar_index: frame.first_bar_index,
            slot_count: frame.slot_count,
            has_lane: frame.projection.live_now_x.is_some(),
            held_tape_end_ms: held.as_ref().and_then(|(_, end_ms)| *end_ms),
            held: held.is_some(),
            current_book_preview: preview(cell),
            current_book_source: projection.current_book,
        },
    )
}

/// Whether `rect` holds the point, every edge inside: the window's own rule.
fn contains(rect: FlowRect, (x, y): (f32, f32)) -> bool {
    rect.left <= x && x <= rect.right && rect.top <= y && y <= rect.bottom
}
