//! The depth layer as a scene: resting liquidity, the coverage gaps and the
//! depth caption.
//!
//! Everything here reads facts the projection already decided and turns
//! them into one mesh and a few marks; the per-frame cost is one clip and one
//! mesh, whatever the book is doing.

use quantick_appearance::color::PremultipliedRgba;
use quantick_appearance::scene::{Align, Ink, Quads, ScenePrim, TextRun};
use quantick_appearance::{FontRole, Token};
use quantick_orderflow::config::painting::GAP_HOVER_PX;
use quantick_orderflow::config::theme::{
    OrderflowRenderStyle, Palette, heat_fill_parts, quantize_heat,
};
use quantick_orderflow::projection::{CARRIED_BOOK_ALPHA, GapMarks, drawn_gaps};
use quantick_orderflow::{HeatmapCell, HeatmapProjection};

use super::{dashed_vertical, layer, rgba, stroke};
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::indicator_scene::SceneLayer;

/// The lane depth caption's offset from the lane's left edge and chart top.
pub(super) const DEPTH_CAPTION_OFFSET: [f32; 2] = [8.0, 30.0];
/// The small print the depth caption and the gap labels share.
const SMALL_PRINT_FONT_PX: f32 = 10.0;
/// Dashes of a gap's boundary: length, then the space between.
pub(super) const GAP_DASH_PX: [f32; 2] = [4.0, 5.0];
/// The shortest lane row, in logical px, that spares a seam: like-coloured
/// neighbouring levels then read one by one instead of merging into a block.
const LEVEL_SEAM_MIN_PX: f32 = 4.0;
/// The canvas line left under each such row.
const LEVEL_SEAM_PX: f32 = 1.0;

/// What the depth layers read of a frame: the projection, where it lands and
/// how it is dressed.
#[derive(Debug, Clone, Copy)]
pub struct FlowFrame<'a> {
    pub projection: &'a HeatmapProjection,
    pub layout: ProjectedLayout<'a>,
    pub style: &'a OrderflowRenderStyle,
    /// The frame's verdict on its current book.
    pub current_book_live: bool,
}

/// The depth's palette as the scene paints it.
pub fn palette_of(style: &OrderflowRenderStyle) -> Palette<PremultipliedRgba> {
    style.colors(PremultipliedRgba::from_premultiplied)
}

/// Resting liquidity and explicit L2 coverage gaps, behind the chart; `None`
/// where no pane draws a layer. `pointer` is where the pointer rests, which
/// a gap answers with its reason.
#[must_use]
pub fn heatmap_background(frame: FlowFrame<'_>, pointer: Option<[f32; 2]>) -> Option<SceneLayer> {
    let style = frame.style.sanitized();
    let palette = palette_of(&style);
    let layout = frame.layout;
    let previews = quantick_orderflow::projection::forward_book_preview(
        &style.live_lane,
        frame.current_book_live,
    );
    // Each pane answers for its own canvas, and a run that crosses the divider
    // is cut at it rather than dropped.
    let clip = layout.layer_clip(style.depth_layer, style.lane_depth_layer)?;
    let mut prims = vec![];
    let mesh = heat_mesh(frame, &style);
    if !mesh.0.is_empty() {
        prims.push(ScenePrim::Quads(mesh));
    }
    if style.lane_depth_layer
        && let Some(caption) = quantick_orderflow::projection::depth_caption(
            &frame.projection.cells,
            style.depth_layer
                && previews
                && layout.current_book_preview_rect(0.0, 1.0).is_positive(),
        )
        && let Some(left) = layout.lane_left_x()
    {
        let at = [
            left + DEPTH_CAPTION_OFFSET[0],
            layout.chart_rect.top + DEPTH_CAPTION_OFFSET[1],
        ];
        text_with_shadow(&mut prims, at, Align::TopLeft, caption, palette.muted_text);
    }
    gaps(&mut prims, frame, &style, pointer);
    Some(layer(clip, prims))
}

/// The coverage gaps alone, for bars whose bands another layer paints.
#[must_use]
pub(super) fn gap_layer(
    frame: FlowFrame<'_>,
    pointer: Option<[f32; 2]>,
) -> Option<SceneLayer> {
    let mut prims = vec![];
    gaps(&mut prims, frame, &frame.style.sanitized(), pointer);
    (!prims.is_empty()).then(|| layer(frame.layout.history_rect(), prims))
}

/// The bands alone of a book fading out: its caption and gaps are the
/// replacing book's.
#[must_use]
pub(super) fn fading_bands(frame: FlowFrame<'_>) -> Option<SceneLayer> {
    let style = frame.style.sanitized();
    let clip = (frame.layout).layer_clip(style.depth_layer, style.lane_depth_layer)?;
    let mesh = heat_mesh(frame, &style);
    (!mesh.0.is_empty()).then(|| layer(clip, vec![ScenePrim::Quads(mesh)]))
}

/// The canvas over each stretch a read just added, thinning with `weight`:
/// its bands come up from as faint as the ones carried there
/// ([`CARRIED_BOOK_ALPHA`]) and never flash brighter than they settle.
#[must_use]
pub(super) fn arriving_veil(frame: FlowFrame<'_>, weight: f32) -> Option<SceneLayer> {
    let (style, layout) = (frame.style, frame.layout);
    let clip = layout.layer_clip(style.depth_layer, style.lane_depth_layer)?;
    let [red, green, blue, _] = style.canvas_background;
    let veil = rgba([red, green, blue], (1.0 - CARRIED_BOOK_ALPHA) * weight);
    let mut mesh = Quads::default();
    for cell in frame.projection.cells.iter() {
        let rect = layout.heat_cell_rect(cell, 1.0, false);
        mesh.gradient_rect([rect.left, rect.top, rect.right, rect.bottom], veil, veil);
    }
    (!mesh.0.is_empty()).then(|| layer(clip, vec![ScenePrim::Quads(mesh)]))
}

/// What reads over bars newer than the drawn frame's last slot.
pub const PENDING_DEPTH_LABEL: &str = "depth catching up";
/// The fewest bars past the frame that are marked: one is a bar that has just
/// opened, which the next published frame covers.
const PENDING_DEPTH_MIN_BARS: usize = 2;

/// Bars on screen newer than the frame's first `bar_slots` slots, whose depth
/// the worker has not built yet: a dashed edge where the frame stops and a
/// label, so the bare canvas there never reads as an empty book. `None` when
/// the frame reaches the newest bar or the history draws no depth.
#[must_use]
pub fn pending_depth(
    layout: ProjectedLayout<'_>,
    bar_slots: usize,
    style: &OrderflowRenderStyle,
) -> Option<SceneLayer> {
    if !style.depth_layer {
        return None;
    }
    let (band, missing) = layout.uncovered_newest(bar_slots)?;
    if missing < PENDING_DEPTH_MIN_BARS {
        return None;
    }
    let palette = palette_of(&style.sanitized());
    let mut prims = vec![];
    let boundary = stroke(1.0, palette.gap_boundary);
    dashed_vertical(
        &mut prims,
        band.left,
        [band.top, band.bottom],
        GAP_DASH_PX,
        boundary,
    );
    // Right-aligned on the band and clipped to the candles' pane, so a narrow
    // band still reads whole.
    let at = [
        band.right - DEPTH_CAPTION_OFFSET[0],
        band.top + DEPTH_CAPTION_OFFSET[1],
    ];
    text_with_shadow(
        &mut prims,
        at,
        Align::TopRight,
        PENDING_DEPTH_LABEL,
        palette.muted_text,
    );
    Some(layer(layout.history_rect(), prims))
}

/// One mesh of every cell's fill, its glow and the current book's preview.
fn heat_mesh(frame: FlowFrame<'_>, style: &OrderflowRenderStyle) -> Quads {
    let layout = frame.layout;
    let previews = quantick_orderflow::projection::forward_book_preview(
        &style.live_lane,
        frame.current_book_live,
    );
    let mut mesh = Quads::default();
    mesh.0
        .reserve(frame.projection.heat_cell_count().saturating_mul(2));
    // Only a zoom-out asks where the frame's own bands begin.
    let read_from = layout.transform.opens_before().then(|| {
        (frame.projection.cells.iter())
            .filter_map(|cell| cell.lead_span)
            .fold(0.0, |from: f64, span| from.min(span.0))
    });
    for cell in frame.projection.heat_cells() {
        let cell = cell.as_ref();
        push_heat_cell(
            &mut mesh,
            cell,
            layout,
            style,
            (previews, frame.current_book_live),
        );
        if let Some(read_from) = read_from
            && let Some(strip) = layout.transform.before_opening(cell, read_from)
        {
            // Placed on the clock painted now; its rows still move.
            let placed = layout.with_transform(layout.transform.price_only());
            push_heat_cell(&mut mesh, &strip, placed, style, (false, false));
        }
    }
    mesh
}

/// One heat band's fill, its glow and the current book's preview onto
/// `mesh`, where `layout` places it; `(previews, live)` are the frame's
/// preview switch and its verdict on its current book.
pub(super) fn push_heat_cell(
    mesh: &mut Quads,
    cell: &HeatmapCell,
    layout: ProjectedLayout<'_>,
    style: &OrderflowRenderStyle,
    (previews, live): (bool, bool),
) {
    let rect = layout.heat_cell_rect(cell, style.min_cell_height, live);
    let in_lane = rect.is_positive();
    if !in_lane && !cell.current_book {
        return;
    }
    let Some((rgb, alpha)) = heat_fill_parts(style, cell.side, cell.intensity, cell.alpha) else {
        return;
    };
    let fill = rgba(rgb, alpha);
    let solid = |mesh: &mut Quads, rect: FlowRect, color| {
        mesh.gradient_rect(corners(rect), color, color);
    };
    let seamed = in_lane.then(|| level_seam(rect)).flatten();
    if in_lane && seamed.is_none() && style.edge_glow > 0.0 {
        let spread = 0.55 + quantize_heat(style.heat_position(cell.intensity)) * 0.85;
        let glow_rect = FlowRect {
            left: rect.left,
            top: rect.top - spread,
            right: rect.right,
            bottom: rect.bottom + spread,
        }
        .intersect(union(layout.span_pane(cell.x0, cell.x1), rect));
        solid(mesh, glow_rect, rgba(rgb, alpha * style.edge_glow));
    }
    // Solid fill (no horizontal gradient), so a short run is a clean block
    // rather than a bright-headed streak.
    if in_lane {
        solid(mesh, seamed.unwrap_or(rect), fill);
    }
    if quantick_orderflow::projection::current_book_preview(cell, previews) {
        let preview = layout.current_book_preview_rect(cell.y0, cell.y1);
        if preview.is_positive() && style.depth_layer {
            solid(mesh, preview, fill);
        }
    }
}

/// A row tall enough to stand as its own price level, less the seam it
/// leaves to the canvas below it; `None` for a shorter row, painted whole.
fn level_seam(rect: FlowRect) -> Option<FlowRect> {
    (rect.height() >= LEVEL_SEAM_MIN_PX).then_some(FlowRect {
        bottom: rect.bottom - LEVEL_SEAM_PX,
        ..rect
    })
}

/// The coverage gaps: a fill, a dashed boundary each side, and the reason
/// beside the pointer over one.
fn gaps(
    prims: &mut Vec<ScenePrim>,
    frame: FlowFrame<'_>,
    style: &OrderflowRenderStyle,
    pointer: Option<[f32; 2]>,
) {
    let layout = frame.layout;
    let palette = palette_of(style);
    let gaps = drawn_gaps(frame.projection, frame.current_book_live);
    let shifted = gaps.filter_map(|gap| layout.transform.gap(gap));
    for gap in shifted {
        // Same two questions the reductions answer, and for the same reason: a
        // coverage gap explains a hole in the *book*, so it belongs to the pane
        // that draws one, and `show_gaps` reached only the legend until now.
        let lead = layout.tape_x(|tape| tape.lead_px(gap.lead_span));
        let pane_draws_book = if lead.is_some() || layout.in_lane(gap.x0) {
            style.lane_depth_layer
        } else {
            style.depth_layer
        };
        if !pane_draws_book || !style.show_gaps || gap.lead_span.is_some() != lead.is_some() {
            continue;
        }
        let (x0, x1) = lead.unwrap_or((layout.x(gap.x0), layout.x(gap.x1)));
        let pane = lead.map_or_else(|| layout.span_pane(gap.x0, gap.x1), |_| layout.lane_rect());
        let rect = FlowRect {
            left: x0.min(x1),
            top: layout.chart_rect.top,
            right: x0.max(x1),
            bottom: layout.chart_rect.bottom,
        }
        .intersect(pane);
        if !rect.is_positive() {
            continue;
        }
        // Against its own pane, not the chart: a gap cut short by the divider
        // ends there because the pane does, and a boundary mark would claim the
        // coverage resumed at a moment it did not.
        let marks = gap_marks(rect, pane, gap.marks_boundary_only());
        if marks.fill {
            prims.push(ScenePrim::Rect(corners(rect), 0.0, palette.gap_fill.into()));
        }
        let boundary = stroke(1.0, palette.gap_boundary);
        for (draw, x) in [
            (marks.left_boundary, rect.left),
            (marks.right_boundary, rect.right),
        ] {
            if draw {
                dashed_vertical(prims, x, [rect.top, rect.bottom], GAP_DASH_PX, boundary);
            }
        }
        // The marks carry no words; the reason reads beside the pointer over one.
        if let Some([x, y]) = pointer
            && (rect.left..=rect.right).contains(&x)
            && (rect.top..=rect.bottom).contains(&y)
            && (marks.fill || rect.right - x <= GAP_HOVER_PX)
        {
            let label = quantick_orderflow::projection::gap_label(&gap.reason);
            let at = [x - GAP_HOVER_PX, y - GAP_HOVER_PX];
            text_with_shadow(prims, at, Align::BottomRight, label, palette.muted_text);
        }
    }
}

/// Which marks a gap's `rect` draws within `pane`; a leading absence is the
/// capture boundary alone.
#[must_use]
pub fn gap_marks(rect: FlowRect, pane: FlowRect, leading: bool) -> GapMarks {
    quantick_orderflow::projection::gap_marks_bounds(
        rect.left, rect.right, pane.left, pane.right, leading,
    )
}

/// `text` as small print at `at`, over a one-pixel shadow.
pub(super) fn text_with_shadow(
    prims: &mut Vec<ScenePrim>,
    [x, y]: [f32; 2],
    align: Align,
    text: &str,
    color: PremultipliedRgba,
) {
    let run = |at, ink| {
        ScenePrim::Text(TextRun {
            at,
            text: text.to_owned(),
            ink,
            align,
            font: FontRole::ChartLabel,
            size: SMALL_PRINT_FONT_PX,
        })
    };
    prims.push(run(
        [x + 1.0, y + 1.0],
        Ink::Token(Token::QuantityShadow, 1.0),
    ));
    prims.push(run([x, y], color.into()));
}

/// `[left, top, right, bottom]` of `rect`.
pub(super) fn corners(rect: FlowRect) -> [f32; 4] {
    [rect.left, rect.top, rect.right, rect.bottom]
}

/// The box holding both.
fn union(a: FlowRect, b: FlowRect) -> FlowRect {
    FlowRect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}
