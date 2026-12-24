//! The passes of a pane whose two halves have a frame each: the trail's
//! layers left of the divider, the tape's right of it, each drawn from its own
//! frame. Halves on one frame share the single pass of [`super`], which reads
//! that frame once.

use quantick_appearance::scene::{ScenePrim, TextMeasure};
use quantick_orderflow::LaneSide;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::frame_stages::StageMarks;

use super::super::bubbles::PaintedBubbles;
use super::super::liquidity_events::DepthOnlyZoom;
use super::{BubblePass, DepthPass, Half, bubble_half, depth_half, with_bubble_context};
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::indicator_scene::SceneLayer;

/// Left of the divider, the live strip there included, and right of it.
fn halves(layout: ProjectedLayout<'_>) -> [FlowRect; 2] {
    let lane = layout.lane_rect();
    [layout.chart_rect.with_right(lane.left), lane]
}

/// `layers` within `half` alone: a mark across the divider is cut at it.
fn cut(mut layers: Vec<SceneLayer>, half: FlowRect) -> Vec<SceneLayer> {
    layers.retain_mut(|layer| {
        let clip = layer.clip.map_or(half, |clip| clip.intersect(half));
        layer.clip = Some(clip);
        layer.prims.retain_mut(|prim| match prim {
            ScenePrim::Quads(quads) => {
                let [left, right] = [clip.left, clip.right];
                quads
                    .0
                    .retain(|quad| quad.rect[0] < right && quad.rect[2] > left);
                !quads.0.is_empty()
            }
            _ => true,
        });
        clip.is_positive() && !layer.prims.is_empty()
    });
    layers
}

/// [`super::depth_layers`] with the candles' half drawn from `trail` and the
/// tape's from `tape`. What a pane keeps from paint to paint steps once, for
/// the half it is about: the strip left of the divider with `trail`, the best
/// bid and ask and the held book with `tape`.
#[must_use]
pub fn depth_layers_apart(
    trail: &DepthPass<'_>,
    tape: &DepthPass<'_>,
    marks: &mut dyn StageMarks,
) -> Vec<SceneLayer> {
    let first = DepthOnlyZoom::default();
    let depth_only = (trail.kept.depth_only_zoom.unwrap_or(&first)).shows_apart(
        (trail.layout.viewport.px_per_bar(), trail.frame.live_edge),
        (tape.layout.lane_width_px, tape.frame.live_edge),
    );
    let [candles, lane] = halves(trail.layout);
    let mut half = |pass, side, rect| {
        let half = Half { side, depth_only };
        let layers = depth_half(pass, Some(half), marks).into_iter();
        cut(layers.map(|(_, layer)| layer).collect(), rect)
    };
    let mut layers = half(trail, LaneSide::Trail, candles);
    layers.extend(half(tape, LaneSide::Tape, lane));
    layers
}

/// `trail` for the candles alone: the tape is never projected for them.
fn candles_of<'a>(trail: &BubblePass<'a>) -> BubblePass<'a> {
    BubblePass {
        style: OrderflowRenderStyle {
            lane_aggression_layer: false,
            ..trail.style.clone()
        },
        ..trail.clone()
    }
}

/// The bubbles both halves paint: `tape`'s own as the pane placed them, and
/// the candles' placed from `trail`.
#[must_use]
pub fn painted_apart(trail: &BubblePass<'_>, tape: PaintedBubbles) -> PaintedBubbles {
    let no_tape = PaintedBubbles::default();
    let candles = with_bubble_context(&candles_of(trail), Some(&no_tape), |context, _| {
        super::super::bubbles::painted_bubbles(context)
    });
    tape.beside(candles.unwrap_or_default(), trail.layout.lane_rect())
}

/// [`super::bubble_layers`] with the candles' half drawn from `trail` and the
/// tape's from `tape`; `painted` is this frame's [`painted_apart`] of them.
#[must_use]
pub fn bubble_layers_apart(
    trail: &BubblePass<'_>,
    tape: &BubblePass<'_>,
    painted: &PaintedBubbles,
    measure: &dyn TextMeasure,
    fold_glyph: &str,
) -> Vec<SceneLayer> {
    let [candles, lane] = halves(trail.layout);
    let write = (measure, fold_glyph);
    let own = painted.sizes_only();
    let side = Some(LaneSide::Trail);
    let mut layers = cut(bubble_half(&candles_of(trail), &own, write, side), candles);
    let side = Some(LaneSide::Tape);
    layers.extend(cut(bubble_half(tape, painted, write, side), lane));
    layers
}
