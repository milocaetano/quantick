//! The tape's best bid and best ask: thin stepped lines over its book.

use std::cell::Cell;

use quantick_appearance::color::PremultipliedRgba;
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke};
use quantick_orderflow::LiveEdge;
use quantick_orderflow::config::BubbleColors;
use quantick_orderflow::config::painting::BBO_LINE_WIDTH_PX;
use quantick_orderflow::projection::{
    HELD_CROSSFADE_FRAMES, bbo_hidden_caption, bbo_strokes, bbo_zoom_needed,
};

use super::heatmap::{FlowFrame, palette_of, text_with_shadow};
use super::layer;
use crate::flow_geometry::ProjectedLayout;
use crate::indicator_scene::SceneLayer;

/// How far the hidden-lines caption sits in from the tape's bottom right.
const CAPTION_INSET_PX: f32 = 8.0;

/// How far the lines have faded in, in frames of [`HELD_CROSSFADE_FRAMES`]:
/// a zoom across their threshold fades them, live and held alike. The pane
/// keeps one across frames; empty, the first frame takes its zoom's answer.
#[derive(Debug, Default)]
pub struct BboFade(Cell<Option<u32>>);

/// How the lines show this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BboView {
    /// Share of the lines' opacity, one once faded in.
    weight: f32,
    /// How much further in the tape must zoom to show them
    /// ([`bbo_zoom_needed`]).
    further: Option<f32>,
}

impl BboFade {
    /// The next frame's view on a tape `lane_px` wide on the clock `edge`;
    /// `None` without a tape. The zoom alone decides where the fade heads.
    #[must_use]
    pub fn step(&self, lane_px: f32, edge: Option<LiveEdge>) -> Option<BboView> {
        let further = bbo_zoom_needed(lane_px, edge?.window_ms);
        let at = match (self.0.get(), further) {
            (None, None) => HELD_CROSSFADE_FRAMES,
            (None, Some(_)) => 0,
            (Some(at), None) => (at + 1).min(HELD_CROSSFADE_FRAMES),
            (Some(at), Some(_)) => at.saturating_sub(1),
        };
        self.0.set(Some(at));
        Some(BboView {
            weight: at as f32 / HELD_CROSSFADE_FRAMES as f32,
            further,
        })
    }
}

/// The projected lines, over the heatmap and under the dots, clipped to the
/// tape, as [`bbo_strokes`] lays them. Every vertex is a tape position, so it
/// maps through the tape alone. Zoomed out past [`bbo_zoom_needed`] the lines
/// give way to a caption at the tape's bottom right saying they are hidden
/// and at what zoom they return.
#[must_use]
pub fn bbo_lines(frame: FlowFrame<'_>, BboView { weight, further }: BboView) -> SceneLayer {
    let (layout, style) = (frame.layout, frame.style);
    let lane = layout.lane_rect();
    let mut prims = vec![];
    if weight > 0.0 {
        let opaque = |[r, g, b]: [u8; 3]| PremultipliedRgba::from_rgb(r, g, b);
        let colors = BubbleColors::resolve(&palette_of(style), &style.bubbles, opaque, |c| {
            [c.r(), c.g(), c.b()]
        });
        let place = |[x, y]: [f64; 2]| [lane_x(layout, x), layout.y_unclamped(y)];
        let paths = &*layout.transform.carried_paths(&frame.projection.bbo_lines);
        let high_up = layout.y_unclamped(0.0) < layout.y_unclamped(1.0);
        prims.extend(bbo_strokes(paths, place, high_up).into_iter().map(|line| {
            let ink = colors
                .for_resting(line.side)
                .gamma_multiply(line.alpha * weight);
            let stroke = Stroke {
                width: BBO_LINE_WIDTH_PX,
                ink: Ink::Rgba(ink),
            };
            ScenePrim::Line(line.points, stroke)
        }));
    }
    if let Some(further) = further.filter(|_| weight == 0.0) {
        // Bottom right, off the depth caption's top-left rows, so both read.
        let at = [
            lane.right - CAPTION_INSET_PX,
            lane.bottom - CAPTION_INSET_PX,
        ];
        let caption = bbo_hidden_caption(further);
        let muted = palette_of(style).muted_text;
        text_with_shadow(&mut prims, at, Align::BottomRight, &caption, muted);
    }
    layer(lane, prims)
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
