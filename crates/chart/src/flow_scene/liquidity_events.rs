//! Liquidity reductions as a scene, drawn after the heat cells and
//! before/around the candle layer.
//!
//! `AggressionAligned` leaves a hole where an aggression met a resting wall;
//! the bubble that took it wears the consumption mark. `DepthOnly` draws a
//! faint violet front and fade, intentionally avoiding the word "cancel": depth
//! alone does not reveal why displayed liquidity decreased. It is a detail for
//! a zoomed-in chart: it fades out as the candles' columns narrow and is gone
//! below [`DEPTH_ONLY_HIDDEN_BELOW_PX`].
//!
//! Three passes, painted in this order: the holes (every reduction's, then
//! the carve behind each consuming bubble), the depth-only tails, and the
//! depth-only fronts on top.

use quantick_appearance::PremultipliedRgba;
use quantick_appearance::color::{RgbaExt, TRANSPARENT};
use quantick_appearance::scene::{Quads, ScenePrim};
use quantick_orderflow::LiquidityEvidence;
use quantick_orderflow::config::theme::{OrderflowRenderStyle, Palette, finite_unit};
use quantick_orderflow::projection::{EventBand, marker_band};

use super::bubbles::BubbleCut;
use super::heatmap::{FlowFrame, corners, palette_of};
use super::layer;
use crate::flow_geometry::FlowRect;
use crate::indicator_scene::SceneLayer;

/// A candle column narrower than this, in pixels, draws no depth-only mark:
/// zoomed out, a violet line per pull buries the map.
pub const DEPTH_ONLY_HIDDEN_BELOW_PX: f32 = 4.0;

/// From this column width, in pixels, depth-only marks draw at full strength;
/// between the two they fade in linearly.
pub const DEPTH_ONLY_FULL_FROM_PX: f32 = 8.0;

/// The tail an unattributed pull leaves on the tape, in pixels: the tape has
/// no bar columns, so its tail is one full-strength column wide.
const TAPE_TAIL_PX: f32 = DEPTH_ONLY_FULL_FROM_PX;

/// How strongly depth-only marks draw over columns `column_px` wide: `0.0`
/// under [`DEPTH_ONLY_HIDDEN_BELOW_PX`], `1.0` from [`DEPTH_ONLY_FULL_FROM_PX`].
#[must_use]
pub fn depth_only_visibility(column_px: f32) -> f32 {
    if !column_px.is_finite() {
        return 0.0;
    }
    ((column_px - DEPTH_ONLY_HIDDEN_BELOW_PX)
        / (DEPTH_ONLY_FULL_FROM_PX - DEPTH_ONLY_HIDDEN_BELOW_PX))
        .clamp(0.0, 1.0)
}

/// The reduction marks over the chart: the holes, then the tails, then the
/// fronts, each one mesh. `cuts` are the painted bubbles that ate liquidity
/// ([`super::bubbles::PaintedBubbles::cuts`]).
#[must_use]
pub fn liquidity_events(frame: FlowFrame<'_>, cuts: &[BubbleCut]) -> SceneLayer {
    let pass = EventPass::new(frame);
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
        front.add_tail(&pass.palette, &mut tail_mesh);
    }
    add_mesh(&mut prims, tail_mesh);

    // Fronts and caps as solid mesh quads: hundreds of stroked segments per
    // frame would pay stroke tessellation each; one mesh keeps the per-frame
    // cost flat during storms of reductions.
    let mut front_mesh = Quads::default();
    for front in fronts {
        front.add_front(&pass.palette, &mut front_mesh);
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
}

impl<'a> EventPass<'a> {
    fn new(frame: FlowFrame<'a>) -> Self {
        let style = frame.style.sanitized();
        let palette = palette_of(&style);
        let canvas = PremultipliedRgba::from_premultiplied(style.canvas_background);
        Self {
            frame,
            style,
            palette,
            canvas,
        }
    }

    /// The hole every shown reduction leaves, plus the front each one will
    /// paint later, in projection order.
    fn carve_event_holes(&self, hole_mesh: &mut Quads, fronts: &mut Vec<EventFront>) {
        let layout = &self.frame.layout;
        let style = &self.style;
        let right_edge = layout.chart_rect.right;

        let shift = layout.lane_shift;
        for event in &self.frame.projection.liquidity_events {
            let Some(x) = shift.map_or(Some(event.x), |shift| shift.point(event.x)) else {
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
            // dropped the legend entry and left every violet mark painting. The
            // legend said the layer was off while the trader looked straight at it.
            let on_tape = layout.in_lane(x);
            let pane_draws_book = if on_tape {
                style.lane_depth_layer
            } else {
                style.depth_layer
            };
            let depth_only = matches!(event.evidence, LiquidityEvidence::DepthOnly);
            let kind_shown = if depth_only {
                style.show_unattributed
            } else {
                style.show_aligned
            };
            if !pane_draws_book || !kind_shown {
                continue;
            }
            // A depth-only pull is a detail of a zoomed-in chart: its columns
            // decide whether it draws at all, and how strongly.
            let column_px = if on_tape {
                TAPE_TAIL_PX
            } else {
                layout.viewport.px_per_bar()
            };
            let visibility = if depth_only {
                depth_only_visibility(column_px)
            } else {
                1.0
            };
            if visibility <= 0.0 {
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
            let hole_w = if full { 14.0 } else { 6.0 + 8.0 * reduction };
            if !depth_only && !(on_tape && style.live_lane.depth_time_averaging) {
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
                    visibility,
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
    /// [`depth_only_visibility`] of its columns, multiplying every alpha.
    visibility: f32,
}

impl EventFront {
    /// The violet fade a depth-only pull leaves.
    fn add_tail(&self, palette: &Palette<PremultipliedRgba>, mesh: &mut Quads) {
        let Self {
            band,
            reduction,
            full,
            pane,
            tail_px,
            visibility,
        } = *self;
        let rect = FlowRect {
            left: band.x,
            top: band.top,
            right: (band.x + tail_px).min(pane.right),
            bottom: band.bottom,
        };
        // A third of the fade it once drew: a hint, never a stain.
        let strength = visibility * if full { 0.13 } else { 0.05 + 0.06 * reduction };
        mesh.gradient_rect(
            corners(rect.intersect(pane)),
            palette.depth_only.gamma_multiply(strength),
            TRANSPARENT,
        );
    }

    /// The front line itself: a solid quad spanning the band at its `x`,
    /// clipped to its pane.
    fn add_front(self, palette: &Palette<PremultipliedRgba>, mesh: &mut Quads) {
        let width = if self.full { 1.6 } else { 1.1 };
        let strength = self.visibility
            * if self.full {
                0.9
            } else {
                0.55 + 0.3 * self.reduction
            };
        let color = palette.depth_only.gamma_multiply(strength);
        let rect = FlowRect {
            left: self.band.x - width * 0.5,
            top: self.band.top,
            right: self.band.x + width * 0.5,
            bottom: self.band.bottom,
        };
        mesh.gradient_rect(corners(rect.intersect(self.pane)), color, color);
    }
}
