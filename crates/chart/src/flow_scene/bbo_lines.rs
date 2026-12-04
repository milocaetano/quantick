//! The tape's best bid and best ask: bold stepped lines over its book.

use quantick_appearance::Token;
use quantick_appearance::color::{PremultipliedRgba, RgbaExt};
use quantick_appearance::scene::{Ink, ScenePrim, Stroke};
use quantick_orderflow::config::BubbleColors;
use quantick_orderflow::projection::bbo_strokes;

use super::ClippedScene;
use super::heatmap::{FlowFrame, palette_of};

/// The projected lines, over the heatmap and under the dots, clipped to the
/// tape, as [`bbo_strokes`] lays them; `None` unless `shown`. Every vertex is
/// a tape position, so it maps through the tape alone.
#[must_use]
pub fn bbo_lines(frame: FlowFrame<'_>, shown: bool) -> Option<ClippedScene> {
    if !shown {
        return None;
    }
    let (layout, style) = (frame.layout, frame.style);
    let tape = layout.with_lane_only();
    let opaque = |[r, g, b]: [u8; 3]| PremultipliedRgba::from_rgb(r, g, b);
    let colors = BubbleColors::resolve(&palette_of(style), &style.bubbles, opaque, |c| {
        [c.r(), c.g(), c.b()]
    });
    let place = |[x, y]: [f64; 2]| [tape.x(x), layout.y_unclamped(y)];
    let high_up = layout.y_unclamped(0.0) < layout.y_unclamped(1.0);
    let prims = bbo_strokes(&frame.projection.bbo_lines, place, high_up)
        .into_iter()
        .map(|stroke| {
            let ink = stroke
                .side
                .map_or(Ink::Token(Token::QuantityShadow, stroke.alpha), |side| {
                    Ink::Rgba(colors.for_resting(side).gamma_multiply(stroke.alpha))
                });
            ScenePrim::Line(
                stroke.points,
                Stroke {
                    width: stroke.width,
                    ink,
                },
            )
        })
        .collect();
    Some(ClippedScene {
        clip: layout.lane_rect(),
        prims,
    })
}
