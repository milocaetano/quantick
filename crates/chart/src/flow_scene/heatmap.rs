//! The depth layer as a scene: resting liquidity, the coverage gaps and the
//! depth caption.
//!
//! Everything here reads facts the projection already decided and turns
//! them into one mesh and a few marks; the per-frame cost is one clip and one
//! mesh, whatever the book is doing.

use std::cmp::Ordering;

use quantick_appearance::color::{PremultipliedRgba, with_opacity};
use quantick_appearance::scene::{Align, Ink, Quads, ScenePrim, Stroke, TextRun};
use quantick_appearance::{FontRole, Token};
use quantick_orderbook::BookSide;
use quantick_orderflow::config::painting::{GAP_EDGE_EPSILON, GAP_HOVER_PX};
use quantick_orderflow::config::theme::{
    OrderflowRenderStyle, Palette, heat_fill_parts, quantize_heat,
};
use quantick_orderflow::projection::{
    BEFORE_CAPTURE, CARRIED_BOOK_ALPHA, GapMarks, book_age_caption,
};
use quantick_orderflow::{HeatmapCell, HeatmapProjection};

use super::strip_glide::StripGlide;
use super::{dashed_vertical, layer, rgba, stroke};
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::indicator_scene::SceneLayer;

/// The lane depth caption's offset from the lane's left edge and chart top.
pub(super) const DEPTH_CAPTION_OFFSET: [f32; 2] = [8.0, 30.0];
/// The small print the depth caption and the gap labels share.
const SMALL_PRINT_FONT_PX: f32 = 10.0;
/// Dashes of a gap's boundary: length, then the space between.
pub(super) const GAP_DASH_PX: [f32; 2] = [4.0, 5.0];
/// Gaps narrower than this and closer than this to each other are one
/// cluster: each keeps its fill, the cluster one dashed boundary each end.
/// Boundaries this close read as one line, and a book that opens a generation
/// with every image would cost a frame hundreds of segments a gap.
const GAP_CLUSTER_PX: f32 = 3.0;
/// Fills this close are drawn as one: nothing between them can be seen.
const GAP_JOIN_PX: f32 = 0.5;

/// Narrow gaps standing together, drawn so far.
struct GapCluster {
    /// The last fill: where it is in the primitives, and its box.
    fill: Option<(usize, FlowRect)>,
    /// The cluster's box.
    rect: FlowRect,
    /// The newest gap's left edge: one left of it starts a cluster of its own.
    newest_left: f32,
    /// Whether the newest gap marks its right boundary.
    right_boundary: bool,
}

impl GapCluster {
    /// The right boundary, owed since the cluster may still grow.
    fn close(self, prims: &mut Vec<ScenePrim>, boundary: Stroke) {
        let Self { rect, .. } = self;
        if self.right_boundary {
            dashed_vertical(
                prims,
                rect.right,
                [rect.top, rect.bottom],
                GAP_DASH_PX,
                boundary,
            );
        }
    }
}
/// The shortest lane row, in logical px, that spares a seam: like-coloured
/// neighbouring levels then read one by one instead of merging into a block.
const LEVEL_SEAM_MIN_PX: f32 = 4.0;
/// The canvas line left under each such row.
const LEVEL_SEAM_PX: f32 = 1.0;

/// The share of the rows read, inward from an edge, whose bands say where a
/// book was recorded for the prices past it ([`fill_unread`]).
const OUTER_ROWS: f32 = 0.25;
/// The least height, and the widest seam between two bars, that count there.
const MIN_UNREAD_PX: f32 = 0.5;

/// A band's intensity and its alpha.
type Heat = (f32, f32);

/// What the depth layers read of a frame: the projection, where it lands and
/// how it is dressed.
#[derive(Debug, Clone, Copy)]
pub struct FlowFrame<'a> {
    pub projection: &'a HeatmapProjection,
    pub layout: ProjectedLayout<'a>,
    pub style: &'a OrderflowRenderStyle,
    /// The market's clock while the pane's tape follows it, never held with
    /// the tape's window, which the book's age is read against; `None` says
    /// nothing of its age.
    pub now_ms: Option<i64>,
    /// The colours the strip's rows had last frame, which they glide from;
    /// `None` paints this frame's colours as they are.
    pub strip: Option<&'a StripGlide>,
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
    let style = frame.style.sanitized().painting(frame.projection);
    let palette = palette_of(&style);
    let layout = frame.layout;
    let previews = style.live_lane.forward_book_preview;
    // Each pane answers for its own canvas, and a run that crosses the divider
    // is cut at it rather than dropped.
    let clip = layout.layer_clip(style.depth_layer, style.lane_depth_layer)?;
    let mut prims = vec![];
    let mesh = heat_mesh(frame, &style, clip);
    if !mesh.0.is_empty() {
        prims.push(ScenePrim::Quads(mesh));
    }
    let previewed =
        style.depth_layer && previews && layout.current_book_preview_rect(0.0, 1.0).is_positive();
    let caption = (style.lane_depth_layer)
        .then(|| quantick_orderflow::projection::depth_caption(&frame.projection.cells, previewed))
        .flatten();
    // A book kept on screen through a long silence says how old it is,
    // wherever it is drawn: the strip, the tape, the space past the candles.
    let aged = book_age_caption(frame.projection.current_book, frame.now_ms);
    let said = match (caption, aged) {
        (Some(caption), Some(aged)) => Some(format!("{caption}\n{aged}")),
        (Some(caption), None) => Some(caption.to_owned()),
        (None, aged) => aged,
    };
    if let Some(said) = said
        && let Some(left) = layout.lane_left_x()
    {
        let at = [
            left + DEPTH_CAPTION_OFFSET[0],
            layout.chart_rect.top + DEPTH_CAPTION_OFFSET[1],
        ];
        text_with_shadow(&mut prims, at, Align::TopLeft, &said, palette.muted_text);
    }
    gaps(&mut prims, frame, &style, pointer);
    Some(layer(clip, prims))
}

/// The coverage gaps alone, for bars whose bands another layer paints.
#[must_use]
pub(super) fn gap_layer(frame: FlowFrame<'_>, pointer: Option<[f32; 2]>) -> Option<SceneLayer> {
    let mut prims = vec![];
    gaps(&mut prims, frame, &frame.style.sanitized(), pointer);
    (!prims.is_empty()).then(|| layer(frame.layout.history_rect(), prims))
}

/// The bands alone of a book fading out: its caption and gaps are the
/// replacing book's.
#[must_use]
pub(super) fn fading_bands(frame: FlowFrame<'_>) -> Option<SceneLayer> {
    let style = frame.style.sanitized().painting(frame.projection);
    let clip = (frame.layout).layer_clip(style.depth_layer, style.lane_depth_layer)?;
    let mesh = heat_mesh(frame, &style, clip);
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

/// How far past the clip a sealed bar's band is still built: more than a
/// glow and the least height of a row can bring back inside.
const CLIP_MARGIN_PX: f32 = 8.0;

/// One mesh of the fill, the glow and the current book's preview of every
/// cell `clip` may show.
fn heat_mesh(frame: FlowFrame<'_>, style: &OrderflowRenderStyle, clip: FlowRect) -> Quads {
    let layout = frame.layout;
    let previews = style.live_lane.forward_book_preview;
    let mut mesh = Quads::default();
    // Only a zoom-out asks where the frame's own bands begin.
    let read_from = layout.transform.opens_before().then(|| {
        (frame.projection.cells.iter())
            .filter_map(|cell| cell.lead_span)
            .fold(0.0, |from: f64, span| from.min(span.0))
    });
    // A glide paints the strip's rows itself, after the bands.
    let glide = frame.strip.filter(|_| previews && style.depth_layer);
    if let (None, Some(unpainted)) = (glide, frame.strip) {
        unpainted.rest();
    }
    let mut rows = vec![];
    let meets = |a: f32, b: f32, low: f32, high: f32| {
        a.max(b) >= low - CLIP_MARGIN_PX && a.min(b) <= high + CLIP_MARGIN_PX
    };
    let slot_shown = |(x0, x1)| meets(layout.x(x0), layout.x(x1), clip.left, clip.right);
    let row_side = |(y0, y1)| {
        let (top, bottom) = (layout.y_unclamped(y0), layout.y_unclamped(y1));
        if meets(top, bottom, clip.top, clip.bottom) {
            Ordering::Equal
        } else {
            top.total_cmp(&clip.top)
        }
    };
    for cell in (frame.projection).shown_heat_cells(slot_shown, row_side) {
        let cell = cell.as_ref();
        push_heat_cell(
            &mut mesh,
            cell,
            layout,
            style,
            (previews && glide.is_none(), true),
        );
        if glide.is_some()
            && quantick_orderflow::projection::current_book_preview(cell, previews)
            && let Some((rgb, alpha)) =
                heat_fill_parts(style, cell.side, cell.intensity, cell.alpha)
        {
            let row = (matches!(cell.side, BookSide::Ask), cell.y0.to_bits());
            rows.push((row, ((cell.y0, cell.y1), rgba(rgb, alpha))));
        }
        if let Some(read_from) = read_from
            && let Some(strip) = layout.transform.before_opening(cell, read_from)
        {
            // Placed on the clock painted now; its rows still move.
            let placed = layout.with_transform(layout.transform.price_only());
            push_heat_cell(&mut mesh, &strip, placed, style, (false, false));
        }
    }
    if let Some(glide) = glide {
        let read_on = (
            frame.projection.effective_grouping,
            frame.projection.price_window,
        );
        for ((y0, y1), fill) in glide.step(read_on, rows) {
            let preview = layout.current_book_preview_rect(y0, y1);
            if preview.is_positive() {
                mesh.gradient_rect(corners(preview), fill, fill);
            }
        }
    }
    let on = read_layout(layout);
    let booked = frame.projection.heat_cells().flat_map(|cell| {
        let heat = (cell.intensity, cell.alpha);
        let strip = read_from
            .and_then(|from| on.transform.before_opening(&cell, from))
            .map(|strip| {
                let placed = on.with_transform(on.transform.price_only());
                (placed.heat_cell_rect(&strip, 0.0, false), heat)
            });
        let ahead = style.depth_layer
            && quantick_orderflow::projection::current_book_preview(&cell, previews);
        let ahead = ahead.then(|| (on.current_book_preview_rect(cell.y0, cell.y1), heat));
        let own = on.heat_cell_rect(&cell, 0.0, true);
        [Some((own, heat)), strip, ahead].into_iter().flatten()
    });
    fill_unread(&mut mesh, layout, style, booked);
    mesh
}

/// Over the prices on screen past the rows `layout` maps, one flat shade: the
/// mean of the bands in the outer rows, as faint as any stand-in. The read is
/// on its way, and what it lands on is never black beside heat. It claims no
/// level, and stands only over the times whose outer rows show a book was
/// recorded. `booked` are the frame's bands, each where [`read_layout`] puts
/// it: there none of the rows is cut away.
pub(super) fn fill_unread(
    mesh: &mut Quads,
    layout: ProjectedLayout<'_>,
    style: &OrderflowRenderStyle,
    booked: impl Iterator<Item = (FlowRect, Heat)>,
) {
    let chart = layout.chart_rect;
    let unread = [(0.0, BookSide::Ask), (1.0, BookSide::Bid)].map(|(edge, side)| {
        let (read, far) = (layout.y_unclamped(edge), layout.y_unclamped(1.0 - edge));
        let (top, bottom) = if read < far {
            (chart.top, read.min(chart.bottom))
        } else {
            (read.max(chart.top), chart.bottom)
        };
        (edge, side, top, bottom)
    });
    if (unread.iter()).all(|(_, _, top, bottom)| bottom - top < MIN_UNREAD_PX) {
        return;
    }
    let mut booked: Vec<_> = booked.filter(|(rect, _)| rect.is_positive()).collect();
    booked.sort_by(|a, b| a.0.left.total_cmp(&b.0.left));
    let on = read_layout(layout);
    for (edge, side, top, bottom) in unread {
        if bottom - top < MIN_UNREAD_PX {
            continue;
        }
        let (read, far) = (on.y_unclamped(edge), on.y_unclamped(1.0 - edge));
        let reach = read + (far - read) * OUTER_ROWS;
        let (outer_top, outer_bottom) = (read.min(reach), read.max(reach));
        let mut runs: Vec<(f32, f32)> = vec![];
        let (mut bands, mut mean) = (0.0, (0.0, 0.0));
        for (rect, (intensity, alpha)) in &booked {
            if rect.top >= outer_bottom || rect.bottom <= outer_top {
                continue;
            }
            bands += 1.0;
            mean.0 += (intensity - mean.0) / bands;
            mean.1 += (alpha - mean.1) / bands;
            match runs.last_mut() {
                Some(run) if rect.left <= run.1 + MIN_UNREAD_PX => run.1 = run.1.max(rect.right),
                _ => runs.push((rect.left, rect.right)),
            }
        }
        let shade = heat_fill_parts(style, side, mean.0, mean.1 * CARRIED_BOOK_ALPHA);
        let Some((rgb, alpha)) = shade else {
            continue;
        };
        let fill = rgba(rgb, alpha);
        for (left, right) in runs {
            mesh.gradient_rect([left, top, right, bottom], fill, fill);
        }
    }
}

/// `layout` with its rows on the axis they were read for, their times as painted.
pub(super) fn read_layout(layout: ProjectedLayout<'_>) -> ProjectedLayout<'_> {
    layout.with_transform(layout.transform.time_only())
}

/// One heat band's fill, its glow and the current book's preview onto
/// `mesh`, where `layout` places it; `(previews, to_edge)` are the frame's
/// preview switch and whether its current rows run to the tape's edge.
pub(super) fn push_heat_cell(
    mesh: &mut Quads,
    cell: &HeatmapCell,
    layout: ProjectedLayout<'_>,
    style: &OrderflowRenderStyle,
    (previews, to_edge): (bool, bool),
) {
    let rect = layout.heat_cell_rect(cell, style.min_cell_height, to_edge);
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

/// The opacity, of 255, of the line where the book starts.
const BOOK_START_OPACITY: u8 = 110;

/// The one mark where the book starts: a thin line down `pane` at `x`.
pub(super) fn start_line(
    x: f32,
    pane: FlowRect,
    palette: &Palette<PremultipliedRgba>,
) -> ScenePrim {
    let ink = with_opacity(palette.muted_text, BOOK_START_OPACITY);
    ScenePrim::Segment([[x, pane.top], [x, pane.bottom]], stroke(1.0, ink))
}

/// The coverage gaps: a fill, a dashed boundary each side, and the reason
/// beside the pointer over one. The stretch before the first book keeps the
/// pane's own background, and on the tape one line stands where the book
/// starts; the candles' line is [`super::uncovered::book_start_line`]'s.
fn gaps(
    prims: &mut Vec<ScenePrim>,
    frame: FlowFrame<'_>,
    style: &OrderflowRenderStyle,
    pointer: Option<[f32; 2]>,
) {
    let layout = frame.layout;
    let palette = palette_of(style);
    let gaps = frame.projection.gaps.iter().map(std::borrow::Cow::Borrowed);
    let shifted = gaps.filter_map(|gap| layout.transform.gap(gap));
    let boundary = stroke(1.0, palette.gap_boundary);
    let fill = |rect| ScenePrim::Rect(corners(rect), 0.0, palette.gap_fill.into());
    let mut cluster: Option<GapCluster> = None;
    // The reasons, drawn over every mark.
    let mut words = Vec::new();
    let mut say_at = |rect: FlowRect, over: bool, reason: &str| {
        if let Some([x, y]) = pointer
            && (rect.left..=rect.right).contains(&x)
            && (rect.top..=rect.bottom).contains(&y)
            && (over || rect.right - x <= GAP_HOVER_PX)
        {
            let label = quantick_orderflow::projection::gap_label(reason);
            let at = [x - GAP_HOVER_PX, y - GAP_HOVER_PX];
            let ink = palette.muted_text;
            text_with_shadow(&mut words, at, Align::BottomRight, label, ink);
        }
    };
    // Where the stretch before the first book ends on the tape: several gaps
    // may cover it, and only the last one ends at the book.
    let mut book_from: Option<f32> = None;
    for gap in shifted {
        // Same two questions the reductions answer, and for the same reason: a
        // coverage gap explains a hole in the *book*, so it belongs to the pane
        // that draws one, so `show_gaps` alone does not decide.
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
        if gap.reason == BEFORE_CAPTURE {
            // No fill says it, so the pointer does.
            say_at(rect, true, &gap.reason);
            // One that ends on the tape may start among the candles.
            let rect = rect.intersect(layout.lane_rect());
            if rect.is_positive() {
                // Open to the end, no book has started.
                let end = if gap.x1 < 1.0 {
                    rect.right
                } else {
                    f32::INFINITY
                };
                book_from = Some(book_from.map_or(end, |x| x.max(end)));
            }
            continue;
        }
        // Against its own pane, not the chart: a gap cut short by the divider
        // ends there because the pane does, and a boundary mark would claim the
        // coverage resumed at a moment it did not.
        let marks = gap_marks(rect, pane, gap.marks_boundary_only());
        let narrow = rect.right - rect.left < GAP_CLUSTER_PX;
        let near = |open: &GapCluster| {
            narrow
                && rect.left >= open.newest_left
                && rect.left <= open.rect.right + GAP_CLUSTER_PX
                && (rect.top, rect.bottom) == (open.rect.top, open.rect.bottom)
        };
        if let Some(open) = cluster.as_mut().filter(|open| near(open)) {
            match open
                .fill
                .filter(|(_, last)| rect.left <= last.right + GAP_JOIN_PX)
            {
                Some((at, last)) if marks.fill => {
                    let right = rect.right.max(last.right);
                    let both = FlowRect { right, ..last };
                    prims[at] = fill(both);
                    open.fill = Some((at, both));
                }
                _ if marks.fill => {
                    open.fill = Some((prims.len(), rect));
                    prims.push(fill(rect));
                }
                _ => {}
            }
            if rect.right >= open.rect.right {
                open.rect.right = rect.right;
                open.right_boundary = marks.right_boundary;
            }
            open.newest_left = rect.left;
        } else {
            if let Some(done) = cluster.take() {
                done.close(prims, boundary);
            }
            let at = prims.len();
            if marks.fill {
                prims.push(fill(rect));
            }
            if marks.left_boundary {
                dashed_vertical(
                    prims,
                    rect.left,
                    [rect.top, rect.bottom],
                    GAP_DASH_PX,
                    boundary,
                );
            }
            let open = GapCluster {
                fill: marks.fill.then_some((at, rect)),
                rect,
                newest_left: rect.left,
                right_boundary: marks.right_boundary,
            };
            // A gap wide enough to read stands alone.
            if narrow {
                cluster = Some(open);
            } else {
                open.close(prims, boundary);
            }
        }
        // The marks carry no words; the reason reads beside the pointer over one.
        say_at(rect, marks.fill, &gap.reason);
    }
    if let Some(done) = cluster {
        done.close(prims, boundary);
    }
    let lane = layout.lane_rect();
    let on_lane = |x: &f32| *x > lane.left && lane.right - x >= GAP_EDGE_EPSILON;
    if let Some(x) = book_from.filter(on_lane) {
        prims.push(start_line(x, lane, &palette));
    }
    prims.append(&mut words);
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
