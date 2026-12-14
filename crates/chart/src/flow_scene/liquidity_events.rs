//! Liquidity reductions as a scene, drawn after the heat cells and
//! before/around the candle layer.
//!
//! `AggressionAligned` leaves a hole where an aggression met a resting wall;
//! the bubble that took it wears the consumption mark. `DepthOnly` draws a
//! calm violet front and fade, intentionally avoiding the word "cancel": depth
//! alone does not reveal why displayed liquidity decreased.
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
use quantick_orderflow::{bubble_radius, side_offset_y};

use super::heatmap::{FlowFrame, corners, palette_of};
use super::layer;
use crate::flow_geometry::FlowRect;
use crate::indicator_scene::SceneLayer;

/// The reduction marks over the chart: the holes, then the tails, then the
/// fronts, each one mesh.
#[must_use]
pub fn liquidity_events(frame: FlowFrame<'_>) -> SceneLayer {
    let pass = EventPass::new(frame);
    let event_count = frame.projection.liquidity_events.len();
    let mut hole_mesh = Quads::default();
    hole_mesh.0.reserve(event_count);
    let mut fronts = Vec::with_capacity(event_count);

    pass.carve_event_holes(&mut hole_mesh, &mut fronts);
    pass.carve_bubble_gaps(&mut hole_mesh);
    let mut prims = vec![];
    add_mesh(&mut prims, hole_mesh);

    // A calm violet ghost fading rightward = "the offer was pulled here": the
    // wall's band ends, the fade marks the pull, and the dark canvas after it
    // shows the level stayed empty. Drawn under the cap lines.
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
            let kind_shown = match event.evidence {
                LiquidityEvidence::AggressionAligned => style.show_aligned,
                LiquidityEvidence::DepthOnly => style.show_unattributed,
            };
            if !pane_draws_book || !kind_shown {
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

            // A dark hole across the band's full height marks where liquidity
            // dropped. On a busy book the level is re-stacked almost immediately;
            // without the hole the fresh wall abuts the old one and looks
            // continuous, hiding that it was consumed. The marker colour drawn on
            // the hole's left edge tells aggression-aligned from unattributed apart.
            let hole_w = if full { 14.0 } else { 6.0 + 8.0 * reduction };
            if !(on_tape && style.live_lane.depth_time_averaging) {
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
            if matches!(event.evidence, LiquidityEvidence::DepthOnly) {
                fronts.push(EventFront {
                    band: front,
                    reduction,
                    full,
                    pane,
                });
            }
        }
    }

    /// Carve a gap around each consumption bubble so a re-stacked wall does not
    /// slide through it: the eaten wall ends, the bubble marks the bite, and the
    /// fresh wall only resumes to the bubble's right.
    fn carve_bubble_gaps(&self, hole_mesh: &mut Quads) {
        let layout = &self.frame.layout;
        let bubbles = &self.style.bubbles;
        let dots = self.frame.projection.volume_dots;
        let shown = |mark: &&quantick_orderflow::AggressionPrimitive| {
            quantick_orderflow::projection::draws_bubble(self.frame.style, mark)
        };
        for trade in self.frame.projection.aggressions.iter().filter(shown) {
            if layout.in_lane(trade.x) && self.style.live_lane.depth_time_averaging {
                continue;
            }
            if trade.matched_fraction <= 0.0 && trade.liquidity_event_ids.is_empty() {
                continue;
            }
            let center = [layout.x(trade.x), layout.y_unclamped(trade.y)];
            let pane = layout.pane(trade.x);
            let inside = (pane.left..=pane.right).contains(&center[0])
                && (pane.top..=pane.bottom).contains(&center[1]);
            if !inside {
                continue;
            }
            // Follow the bubble's own vertical nudge, so the carved gap stays
            // centred on the bubble that will be drawn over it.
            let nudge = side_offset_y(trade.side, bubbles.side_offset_for(dots), layout.inverted);
            let center = [center[0], center[1] + nudge];
            let r = bubble_radius(trade.size, bubbles.min_radius, bubbles.max_radius);
            // Carve from the bubble's midriff rightward: the eaten wall still
            // touches the bubble's left half (the bubble reads as biting into
            // it), while re-stacked liquidity cannot slide through to the right.
            let carve = FlowRect {
                left: center[0] - r * 0.4,
                top: center[1] - r - 2.0,
                right: (center[0] + r + 4.0).min(pane.right),
                bottom: center[1] + r + 2.0,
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
}

impl EventFront {
    /// The violet fade a depth-only pull leaves.
    fn add_tail(&self, palette: &Palette<PremultipliedRgba>, mesh: &mut Quads) {
        let Self {
            band,
            reduction,
            full,
            pane,
        } = *self;
        let tail = if full { 22.0 } else { 10.0 + 10.0 * reduction };
        let rect = FlowRect {
            left: band.x,
            top: band.top,
            right: (band.x + tail).min(pane.right),
            bottom: band.bottom,
        };
        let strength = if full { 0.38 } else { 0.16 + 0.18 * reduction };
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
        let strength = if self.full {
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
