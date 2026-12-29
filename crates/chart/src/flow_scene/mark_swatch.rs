//! The help's pictures: each mark as the pane paints it, over a strip of its
//! book on its own ground, in its own colours. Bubbles go through the chart's
//! [`bubble`] in the tape's look; a Trail given another one is not pictured.

use super::bubble::{BubbleMark, bubble, style_colors};
use super::heatmap::palette_of;
use super::style_sample::colours_sample;
use super::{dashed_vertical, rgba, stroke};
use crate::flow_geometry::FlowRect;
use crate::flow_words::marks::Mark;
use quantick_appearance::PremultipliedRgba;
use quantick_appearance::color::TRANSPARENT;
use quantick_appearance::scene::{Quads, ScenePrim};
use quantick_engine::Side;
use quantick_orderflow::BubbleStyle;
use quantick_orderflow::config::painting::PREVIEW_MATCHED_FRACTION;
use quantick_orderflow::config::theme::OrderflowRenderStyle;

/// A picture's size, in points.
pub const SWATCH_PX: [f32; 2] = [44.0, 20.0];

/// The book strip's half height, and the bubble's radius.
const BAND_HALF_PX: f32 = 3.5;
const RADIUS_PX: f32 = 5.0;
/// How large a level a wall and a quiet strip stand for, on the ramp.
const WALL: f32 = 0.72;
const QUIET: f32 = 0.3;
/// The share of the picture a tail reaches past its line.
const TAIL: f32 = 0.2;

/// `mark` inside `rect`, on `style`'s own ground.
#[must_use]
pub fn mark_swatch(mark: Mark, rect: FlowRect, style: &OrderflowRenderStyle) -> Vec<ScenePrim> {
    let palette = palette_of(style);
    let [r, g, b, a] = style.canvas_background;
    let ground = PremultipliedRgba::from_premultiplied([r, g, b, a]);
    let mut prims = vec![ScenePrim::Rect(corners(rect), 0.0, ground.into())];
    let x = |share: f32| rect.left + (rect.right - rect.left) * share;
    let middle = (rect.top + rect.bottom) / 2.0;
    let band = |from: f32, to: f32| [x(from), middle - BAND_HALF_PX, x(to), middle + BAND_HALF_PX];
    let level = |size: f32| rgba(style.thermal_rgb(size), 1.0);
    let mut book = Quads::default();
    match mark {
        Mark::Heat => {
            let [left, top, right, bottom] = band(0.0, 1.0);
            let strip = FlowRect {
                left,
                top,
                right,
                bottom,
            };
            prims.extend(colours_sample(strip, style));
        }
        Mark::Matched => {
            // The notch is bare ground; the arc is on the bubble beside it.
            for (from, to) in [(0.0, 0.14), (0.38, 1.0)] {
                book.gradient_rect(band(from, to), level(WALL), level(WALL));
            }
            prims.push(ScenePrim::Quads(book));
            let matched = Some(PREVIEW_MATCHED_FRACTION);
            push_bubble(&mut prims, [x(0.72), middle], 1.0, matched, style);
        }
        Mark::Unattributed => {
            book.gradient_rect(band(0.0, 1.0), level(QUIET), level(QUIET));
            let tail = palette.depth_only.gamma_multiply(0.13);
            book.gradient_rect(band(0.45, 0.45 + TAIL), tail, TRANSPARENT);
            let line = palette.depth_only.gamma_multiply(0.9);
            let [left, top, _, bottom] = band(0.45, 1.0);
            book.gradient_rect(
                [left - 0.8, top - 2.0, left + 0.8, bottom + 2.0],
                line,
                line,
            );
            prims.push(ScenePrim::Quads(book));
        }
        Mark::Gap => {
            for (from, to) in [(0.0, 0.25), (0.75, 1.0)] {
                book.gradient_rect(band(from, to), level(QUIET), level(QUIET));
            }
            prims.push(ScenePrim::Quads(book));
            let gap = [x(0.25), rect.top, x(0.75), rect.bottom];
            prims.push(ScenePrim::Rect(gap, 0.0, palette.gap_fill.into()));
            for at in [gap[0], gap[2]] {
                let line = stroke(1.0, palette.gap_boundary);
                dashed_vertical(&mut prims, at, [rect.top, rect.bottom], [2.0, 1.5], line);
            }
        }
        Mark::Buy | Mark::Sell | Mark::Both => {
            let buy_share = match mark {
                Mark::Buy => 1.0,
                Mark::Sell => 0.0,
                _ => 0.65,
            };
            push_bubble(&mut prims, [x(0.5), middle], buy_share, None, style);
        }
    }
    prims
}

fn corners(rect: FlowRect) -> [f32; 4] {
    [rect.left, rect.top, rect.right, rect.bottom]
}

/// One print at the picture's size, dressed as a large one is.
fn push_bubble(
    prims: &mut Vec<ScenePrim>,
    center: [f32; 2],
    buy_share: f32,
    matched: Option<f32>,
    style: &OrderflowRenderStyle,
) {
    let look = BubbleStyle {
        min_radius: RADIUS_PX,
        max_radius: RADIUS_PX,
        detail_min_radius: 0.0,
        readable_min_radius: 0.0,
        halo_strength: 0.0,
        ..style.bubbles.clone()
    };
    let mark = BubbleMark {
        center,
        radius: RADIUS_PX,
        side: if buy_share >= 0.5 {
            Side::Buy
        } else {
            Side::Sell
        },
        size: 1.0,
        matched,
        buy_share,
        folded: 0,
    };
    bubble(prims, mark, &look, &style_colors(style));
}
