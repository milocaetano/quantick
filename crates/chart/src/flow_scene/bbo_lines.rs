//! The tape's best bid and best ask: bold stepped lines over its book.

use std::cell::Cell;

use quantick_appearance::Token;
use quantick_appearance::color::{PremultipliedRgba, RgbaExt};
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke};
use quantick_orderflow::config::BubbleColors;
use quantick_orderflow::projection::{bbo_hidden_caption, bbo_strokes, bbo_zoom_needed};

use super::heatmap::{FlowFrame, palette_of, text_with_shadow};
use super::layer;
use crate::flow_geometry::ProjectedLayout;
use crate::indicator_scene::SceneLayer;

/// How far the hidden-lines caption sits in from the tape's bottom right.
const CAPTION_INSET_PX: f32 = 8.0;

/// Whether the live tape and the held tape showed their lines last frame,
/// for [`bbo_zoom_needed`]'s hysteresis. The pane keeps one across frames.
#[derive(Debug, Default)]
pub struct BboZoom {
    pub live: Cell<bool>,
    pub held: Cell<bool>,
}

/// The projected lines, over the heatmap and under the dots, clipped to the
/// tape, as [`bbo_strokes`] lays them; `None` unless `shown`. Every vertex is
/// a tape position, so it maps through the tape alone. Zoomed out past
/// [`bbo_zoom_needed`] the lines give way to a caption at the tape's bottom
/// right saying they are hidden and at what zoom they return. `drawn` says
/// whether they were drawn last frame and keeps this frame's answer; `None`
/// decides from this frame alone.
#[must_use]
pub fn bbo_lines(
    frame: FlowFrame<'_>,
    shown: bool,
    drawn: Option<&Cell<bool>>,
) -> Option<SceneLayer> {
    if !shown {
        return None;
    }
    let (layout, style) = (frame.layout, frame.style);
    let opaque = |[r, g, b]: [u8; 3]| PremultipliedRgba::from_rgb(r, g, b);
    let colors = BubbleColors::resolve(&palette_of(style), &style.bubbles, opaque, |c| {
        [c.r(), c.g(), c.b()]
    });
    let place = |[x, y]: [f64; 2]| [lane_x(layout, x), layout.y_unclamped(y)];
    let paths = &*layout.transform.carried_paths(&frame.projection.bbo_lines);
    let hidden = bbo_zoom_needed(paths, place, drawn.is_some_and(Cell::get));
    if let Some(drawn) = drawn {
        drawn.set(hidden.is_none());
    }
    if let Some(further) = hidden {
        let lane = layout.lane_rect();
        // Bottom right, off the depth caption's top-left rows, so both read.
        let at = [
            lane.right - CAPTION_INSET_PX,
            lane.bottom - CAPTION_INSET_PX,
        ];
        let mut prims = vec![];
        let caption = bbo_hidden_caption(further);
        let muted = palette_of(style).muted_text;
        text_with_shadow(&mut prims, at, Align::BottomRight, &caption, muted);
        return Some(layer(lane, prims));
    }
    let high_up = layout.y_unclamped(0.0) < layout.y_unclamped(1.0);
    let prims = bbo_strokes(paths, place, high_up)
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
    Some(layer(layout.lane_rect(), prims))
}

/// Screen x of a line vertex on the tape's clock ([`MarketTransform::line_x`]):
/// one the shift moved before the opening runs on left of it, clipped there,
/// rather than piling onto the divider.
///
/// [`MarketTransform::line_x`]: quantick_orderflow::projection::MarketTransform::line_x
fn lane_x(layout: ProjectedLayout<'_>, x: f64) -> f32 {
    let tape = layout.with_lane_only();
    let shift = layout.transform;
    if !shift.moves_time() {
        return tape.x(x);
    }
    let regions = layout.slot_count.max(1) as f64;
    let opening = (regions - 1.0) / regions;
    let x = shift.line_x(x);
    if x >= opening {
        return tape.x(x);
    }
    let before = ((x - opening) * regions) as f32 * layout.lane_width_px;
    tape.x(opening) + before
}
