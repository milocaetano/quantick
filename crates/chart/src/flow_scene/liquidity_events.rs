//! Liquidity reductions as a scene, drawn after the heat cells and
//! before/around the candle layer.
//!
//! `AggressionAligned` leaves a hole where an aggression met a resting wall;
//! the bubble that took it wears the consumption mark. On the tape the hole
//! covers at most [`TAPE_HOLE_MAX_S`] of market time, so a price walking
//! through a long tape never paints ground over the book. `DepthOnly` draws a
//! faint violet front and fade, intentionally avoiding the word "cancel": depth
//! alone does not reveal why displayed liquidity decreased. It is a detail for
//! a zoomed-in chart: each side draws it only while a second of market time
//! is at least [`DEPTH_ONLY_SHOWN_FROM_PT_PER_S`] wide ([`DepthOnlyZoom`]).
//! It lands on whole device pixels, so a mark the clock slides keeps its size
//! every frame.
//!
//! Three passes, painted in this order: the holes (every reduction's, then
//! the carve behind each consuming bubble), the depth-only tails, and the
//! depth-only fronts on top.

use std::cell::Cell;

use quantick_appearance::PremultipliedRgba;
use quantick_appearance::color::TRANSPARENT;
use quantick_appearance::scene::{Quads, ScenePrim};
use quantick_orderflow::config::theme::{OrderflowRenderStyle, Palette, finite_unit};
use quantick_orderflow::projection::{EventBand, marker_band};
use quantick_orderflow::{LiquidityEvidence, LiveEdge};

use super::bubbles::BubbleCut;
use super::heatmap::{FlowFrame, corners, palette_of};
use super::layer;
use crate::candle_pixels::crisp_line;
use crate::flow_geometry::FlowRect;
use crate::indicator_scene::SceneLayer;

/// Points a second of market time must span, on the candles or the tape,
/// for depth-only marks to show there: zoomed out, a violet line per pull
/// buries the map, so none is drawn. A 30-minute tape or a Tick·50 trail
/// two minutes wide is far below it; a one-minute tape is above it.
pub const DEPTH_ONLY_SHOWN_FROM_PT_PER_S: f32 = 12.0;

/// Shown marks stay until a second narrows below this: a zoom resting near
/// [`DEPTH_ONLY_SHOWN_FROM_PT_PER_S`] never flickers them on and off.
pub const DEPTH_ONLY_HIDDEN_BELOW_PT_PER_S: f32 = 9.0;

/// The tail an unattributed pull leaves on the tape, in points: the tape has
/// no bar columns.
const TAPE_TAIL_PX: f32 = 8.0;

/// The most market time, in seconds, a hole covers on the tape: a one-minute
/// tape 560 points wide keeps the widest one whole, a longer one narrows it.
const TAPE_HOLE_MAX_S: f32 = 1.5;

/// The narrowest hole drawn, in points.
const MIN_HOLE_PX: f32 = 1.5;

/// Whether each side shows depth-only marks at its zoom, with the hysteresis
/// between [`DEPTH_ONLY_HIDDEN_BELOW_PT_PER_S`] and
/// [`DEPTH_ONLY_SHOWN_FROM_PT_PER_S`]. The pane keeps one across frames.
#[derive(Debug, Default)]
pub struct DepthOnlyZoom {
    candles: Cell<bool>,
    tape: Cell<bool>,
}

impl DepthOnlyZoom {
    /// Whether the candles, `px_per_bar` wide, and the tape, `lane_px` wide,
    /// show the marks on the clock `edge`, remembered for the next frame.
    /// A bar spans the edge's typical bar duration, one second without an
    /// edge; the tape spans its window, and shows none without an edge.
    #[must_use]
    pub fn shows(&self, px_per_bar: f32, lane_px: f32, edge: Option<LiveEdge>) -> (bool, bool) {
        self.shows_apart((px_per_bar, edge), (lane_px, edge))
    }

    /// [`Self::shows`] with each side on the clock of its own frame.
    #[must_use]
    pub fn shows_apart(
        &self,
        (px_per_bar, trail): (f32, Option<LiveEdge>),
        (lane_px, tape): (f32, Option<LiveEdge>),
    ) -> (bool, bool) {
        let bar_s = trail.map_or(1.0, |edge| seconds(edge.reference_ms));
        let candles = gate(&self.candles, px_per_bar / bar_s);
        let tape = gate(&self.tape, tape_pt_per_s(lane_px, tape).unwrap_or(0.0));
        (candles, tape)
    }
}

fn seconds(ms: i64) -> f32 {
    ms.max(1) as f32 / 1_000.0
}

/// The points a second of market time spans on a tape `lane_px` wide on the
/// clock `edge`; `None` without one.
#[must_use]
pub fn tape_pt_per_s(lane_px: f32, edge: Option<LiveEdge>) -> Option<f32> {
    edge.map(|edge| lane_px / seconds(edge.window_ms))
}

/// `shown`'s next state at `pt_per_s` points a second.
fn gate(shown: &Cell<bool>, pt_per_s: f32) -> bool {
    let from = if shown.get() {
        DEPTH_ONLY_HIDDEN_BELOW_PT_PER_S
    } else {
        DEPTH_ONLY_SHOWN_FROM_PT_PER_S
    };
    let next = pt_per_s.is_finite() && pt_per_s >= from;
    shown.set(next);
    next
}

/// How the depth-only marks and the tape's holes land this frame.
#[derive(Debug, Clone, Copy)]
pub struct DepthOnlyMarks {
    /// [`tape_pt_per_s`], which narrows the tape's holes.
    pub tape_pt_per_s: Option<f32>,
    /// Each side is zoomed in enough ([`DepthOnlyZoom::shows`]).
    pub on_candles: bool,
    pub on_tape: bool,
    /// Device pixels per point, which the marks snap to.
    pub pixels_per_point: f32,
}

/// The reduction marks over the chart: the holes, then the tails, then the
/// fronts, each one mesh. `cuts` are the painted bubbles that ate liquidity
/// ([`super::bubbles::PaintedBubbles::cuts`]).
#[must_use]
pub fn liquidity_events(
    frame: FlowFrame<'_>,
    cuts: &[BubbleCut],
    depth_only: DepthOnlyMarks,
) -> SceneLayer {
    let pass = EventPass::new(frame, depth_only);
    let event_count = frame.projection.liquidity_events.len();
    let mut hole_mesh = Quads::default();
    hole_mesh.0.reserve(event_count);
    let mut fronts = Vec::with_capacity(event_count);

    pass.carve_event_holes(&mut hole_mesh, &mut fronts);
    pass.carve_bubble_gaps(&mut hole_mesh, cuts);
    let mut prims = vec![];
    add_mesh(&mut prims, hole_mesh);

    // A faint violet ghost fading rightward = "the offer was pulled here",
    // one column long. Drawn under the front lines.
    let mut tail_mesh = Quads::default();
    for front in &fronts {
        front.add_tail(
            &pass.palette,
            pass.depth_only.pixels_per_point,
            &mut tail_mesh,
        );
    }
    add_mesh(&mut prims, tail_mesh);

    // Fronts and caps as solid mesh quads: hundreds of stroked segments per
    // frame would pay stroke tessellation each; one mesh keeps the per-frame
    // cost flat during storms of reductions.
    let mut front_mesh = Quads::default();
    for front in fronts {
        front.add_front(
            &pass.palette,
            pass.depth_only.pixels_per_point,
            &mut front_mesh,
        );
    }
    add_mesh(&mut prims, front_mesh);
    layer(frame.layout.chart_rect, prims)
}

fn add_mesh(prims: &mut Vec<ScenePrim>, mesh: Quads) {
    if !mesh.0.is_empty() {
        prims.push(ScenePrim::Quads(mesh));
    }
}

/// What every reduction pass reads, resolved once per frame: the sanitized
/// style, its palette and the canvas it paints on.
struct EventPass<'a> {
    frame: FlowFrame<'a>,
    style: OrderflowRenderStyle,
    palette: Palette<PremultipliedRgba>,
    canvas: PremultipliedRgba,
    depth_only: DepthOnlyMarks,
}

impl<'a> EventPass<'a> {
    fn new(frame: FlowFrame<'a>, depth_only: DepthOnlyMarks) -> Self {
        let style = frame.style.sanitized();
        let palette = palette_of(&style);
        let canvas = PremultipliedRgba::from_premultiplied(style.canvas_background);
        Self {
            frame,
            style,
            palette,
            canvas,
            depth_only,
        }
    }

    /// The hole every shown reduction leaves, plus the front each one will
    /// paint later, in projection order.
    fn carve_event_holes(&self, hole_mesh: &mut Quads, fronts: &mut Vec<EventFront>) {
        let layout = &self.frame.layout;
        let style = &self.style;
        let right_edge = layout.chart_rect.right;

        let shift = layout.transform;
        for event in &self.frame.projection.liquidity_events {
            let Some(x) = shift.point(event.x) else {
                continue;
            };
            // Two questions, both answered here because nowhere else asks.
            //
            // Does the pane this mark lands on still draw a book? A reduction is a
            // statement about the order book, so it goes when the book does — and
            // *per pane*, because the two switched apart: the candles' map off with
            // the tape's still on has to clear the candles and leave the tape, which
            // is exactly the state the report came from.
            //
            // And is this kind switched on? The projection filters these events by
            // *threshold* and never by the trader's choice — deliberately, since
            // both kinds are factual and the retained history stays complete — so
            // with nothing checking here, unticking "L2 reduction (unattributed)"
            // would leave every violet mark painting under a row that says off.
            let on_tape = layout.in_lane(x);
            let pane_draws_book = if on_tape {
                style.lane_depth_layer
            } else {
                style.depth_layer
            };
            let evidence = if on_tape {
                Some(event.evidence)
            } else {
                event.on_candles
            };
            let Some(evidence) = evidence else {
                continue;
            };
            let depth_only = matches!(evidence, LiquidityEvidence::DepthOnly);
            let kind_shown = if depth_only {
                style.show_unattributed
            } else {
                style.show_aligned
            };
            if !pane_draws_book || !kind_shown {
                continue;
            }
            // A depth-only pull is a detail of a zoomed-in chart: the
            // candles' zoom decides whether it draws at all.
            let column_px = if on_tape {
                TAPE_TAIL_PX
            } else {
                layout.viewport.px_per_bar()
            };
            let side_shows = if on_tape {
                self.depth_only.on_tape
            } else {
                self.depth_only.on_candles
            };
            if depth_only && !side_shows {
                continue;
            }
            let band = layout.event_band(x, event.y0, event.y1, style.min_cell_height);
            if band.x < layout.chart_rect.left - 1.0 || band.x > right_edge + 1.0 {
                continue;
            }
            // Every mark below reaches to the *right* of the level it happened at,
            // so each one stops at the edge of its own pane: a reduction beside the
            // divider must not bleed its hole and its tail across the tape.
            let pane = layout.pane(x);

            let reduction = finite_unit(event.fraction);
            let full = event.full_removal;
            let front = marker_band(band, reduction, full);

            // A dark hole across the band's full height marks where an
            // aggression consumed liquidity. On a busy book the level is
            // re-stacked almost immediately; without the hole the fresh wall
            // abuts the old one and looks continuous, hiding that it was
            // consumed. A depth-only pull carves none: its cause is unknown,
            // and a hole per pull riddled the map.
            let widest = if full { 14.0 } else { 6.0 + 8.0 * reduction };
            let hole_w = match self.depth_only.tape_pt_per_s {
                Some(pt_per_s) if on_tape => (TAPE_HOLE_MAX_S * pt_per_s).min(widest),
                _ => widest,
            };
            let carves = !depth_only && hole_w >= MIN_HOLE_PX;
            if carves && !(on_tape && style.live_lane.depth_time_averaging) {
                let hole = FlowRect {
                    left: band.x,
                    top: band.top,
                    right: (band.x + hole_w).min(pane.right),
                    bottom: band.bottom,
                };
                self.solid(hole_mesh, hole.intersect(pane), self.canvas);
            }

            // An aligned bite paints no line on the book: at the top of a busy
            // book every print is one, and a front per print buried the map
            // under strokes. Its hole and the crown on the bubble that took it
            // already say where and who.
            if depth_only {
                fronts.push(EventFront {
                    band: front,
                    reduction,
                    full,
                    pane,
                    tail_px: column_px,
                });
            }
        }
    }

    /// Carve a gap around each consumption bubble so a re-stacked wall does not
    /// slide through it: the eaten wall ends, the bubble marks the bite, and the
    /// fresh wall only resumes to the bubble's right. Each gap is centred on
    /// the bubble as painted, at its painted radius.
    fn carve_bubble_gaps(&self, hole_mesh: &mut Quads, cuts: &[BubbleCut]) {
        for &BubbleCut {
            center: [x, y],
            radius: r,
            pane,
        } in cuts
        {
            // Carve from the bubble's midriff rightward: the eaten wall still
            // touches the bubble's left half (the bubble reads as biting into
            // it), while re-stacked liquidity cannot slide through to the right.
            let carve = FlowRect {
                left: x - r * 0.4,
                top: y - r - 2.0,
                right: (x + r + 4.0).min(pane.right),
                bottom: y + r + 2.0,
            };
            self.solid(hole_mesh, carve.intersect(pane), self.canvas);
        }
    }

    fn solid(&self, mesh: &mut Quads, rect: FlowRect, color: PremultipliedRgba) {
        mesh.gradient_rect(corners(rect), color, color);
    }
}

/// The line and fade an unattributed reduction paints on the book.
#[derive(Debug, Clone, Copy)]
struct EventFront {
    band: EventBand,
    reduction: f32,
    full: bool,
    /// The pane this reduction happened in — the candles' or the tape's.
    /// Every mark it draws is clipped to it.
    pane: FlowRect,
    /// How far right its fade reaches: one column.
    tail_px: f32,
}

impl EventFront {
    fn width(self) -> f32 {
        if self.full { 1.6 } else { 1.1 }
    }

    /// The front as painted: its `(left, right)` and `(top, bottom)` on
    /// whole device pixels, at least one each way. Painted where it fell, a
    /// sub-pixel line covered one device column on one frame and two on the
    /// next as the clock slid it: the marks trembled.
    fn crisp(self, pixels_per_point: f32) -> ((f32, f32), (f32, f32)) {
        let (centre, width) = crisp_line(self.band.x, self.width(), pixels_per_point);
        (
            (centre - width * 0.5, centre + width * 0.5),
            crisp_span(self.band.top, self.band.height(), pixels_per_point),
        )
    }

    /// The violet fade a depth-only pull leaves, from the front's left edge.
    fn add_tail(
        &self,
        palette: &Palette<PremultipliedRgba>,
        pixels_per_point: f32,
        mesh: &mut Quads,
    ) {
        let Self {
            reduction,
            full,
            pane,
            tail_px,
            ..
        } = *self;
        let ((left, _), (top, bottom)) = self.crisp(pixels_per_point);
        let rect = FlowRect {
            left,
            top,
            right: (left + tail_px).min(pane.right),
            bottom,
        };
        // A third of the fade it once drew: a hint, never a stain.
        let strength = if full { 0.13 } else { 0.05 + 0.06 * reduction };
        mesh.gradient_rect(
            corners(rect.intersect(pane)),
            palette.depth_only.gamma_multiply(strength),
            TRANSPARENT,
        );
    }

    /// The front line itself: a solid quad spanning the band at its `x`,
    /// clipped to its pane.
    fn add_front(
        self,
        palette: &Palette<PremultipliedRgba>,
        pixels_per_point: f32,
        mesh: &mut Quads,
    ) {
        let strength = if self.full {
            0.9
        } else {
            0.55 + 0.3 * self.reduction
        };
        let color = palette.depth_only.gamma_multiply(strength);
        let ((left, right), (top, bottom)) = self.crisp(pixels_per_point);
        let rect = FlowRect {
            left,
            top,
            right,
            bottom,
        };
        mesh.gradient_rect(corners(rect.intersect(self.pane)), color, color);
    }
}

/// `(top, bottom)` of a span `height` points tall from `top`, on whole device
/// pixels: the height rounds once, at least one pixel, so a span the axis
/// slides keeps it.
fn crisp_span(top: f32, height: f32, pixels_per_point: f32) -> (f32, f32) {
    let dpr = if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
        pixels_per_point
    } else {
        1.0
    };
    let top_px = (top * dpr).round();
    let height_px = (height * dpr).round().max(1.0);
    (top_px / dpr, (top_px + height_px) / dpr)
}
