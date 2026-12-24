//! The order-flow pane's paint passes, composed from its scenes: which layers
//! the depth pass, the bubble pass and the key draw, in which order and under
//! which clip.
//!
//! The pane hands in its frame, its render style and what its state says: a
//! held tape, the tape's memories, FLOW replacing the history. Every choice
//! about what is drawn where is made here; the window's scene painter only
//! blits the layers.

mod sides;
pub use sides::{bubble_layers_apart, depth_layers_apart, painted_apart};

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::Arc;

use quantick_appearance::scene::{Quad, ScenePrim, TextMeasure};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::frame_stages::{FrameStage, StageMarks};
use quantick_orderflow::kept_screen::{KeptMarks, KeptScreen, MarksFade, retain_marks};
use quantick_orderflow::projection::{
    CarriedTape, HeldHeat, PastTape, TapeDotMemory, TapeHorizontalGeometry, held_marks_at,
};
use quantick_orderflow::{DotRungMemory, LaneSide, LiveEdge};

use super::bbo_lines::{BboFade, bbo_lines};
use super::bubbles::{PaintedBubbles, aggression_bubbles};
use super::context::{RenderContext, TapeProjector};
use super::heatmap::{FlowFrame, arriving_veil, fading_bands, gap_layer, heatmap_background};
use super::kept_bars::{marks_band, marks_layout};
use super::lane::{averaged_book_label, feed_gap_marks, live_lane_marks, past_tape_edge};
use super::legend::compact_legend;
use super::liquidity_events::{DepthOnlyMarks, DepthOnlyZoom, liquidity_events, tape_pt_per_s};
use super::strip_glide::StripGlide;
use super::uncovered::{KeptHeat, replaced_heat, uncovered_depth, uncovered_slots};
use crate::flow_execution::FlowRegionVisual;
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::indicator_scene::SceneLayer;

/// What the depth pass draws from: the frame, its layout turned with the
/// candles, and the pane's tape.
pub struct DepthPass<'a> {
    pub frame: &'a VisibleOrderflow,
    pub layout: ProjectedLayout<'a>,
    pub style: &'a OrderflowRenderStyle,
    /// What the pane keeps beside the frame.
    pub kept: KeptFlow<'a>,
    /// The tape's right edge is live, so the frame's book covers its lane too.
    pub tape_live: bool,
    /// Where the pointer hovers, for the current book's preview.
    pub pointer: Option<[f32; 2]>,
    /// The best bid and ask lines are drawn.
    pub bbo_lines: bool,
    /// The `(low, high)` price axis painted now, which the frame's rows are
    /// moved onto ([`ProjectedLayout::on_frame`]) until the worker projects it.
    pub price_range: (f64, f64),
    /// The frame's bubbles as the bubble pass paints them: the liquidity
    /// they ate is carved around them.
    pub bubbles: Option<&'a PaintedBubbles>,
    /// Device pixels per point, which the reduction marks snap to.
    pub pixels_per_point: f32,
}

/// What the pane keeps beside the frame it paints.
#[derive(Clone, Copy)]
pub struct KeptFlow<'a> {
    /// The book beside a tape held in the past, on the tape's clock.
    pub held: Option<&'a HeldHeat>,
    /// What earlier frames drew on the bars this one was not built over, and
    /// what it replaced. Not optional: a pane that kept nothing would clear.
    pub screen: &'a KeptScreen,
    /// Whether each side showed depth-only marks last frame; `None`
    /// decides from this frame's zoom alone.
    pub depth_only_zoom: Option<&'a DepthOnlyZoom>,
    /// How far the best bid and ask lines have faded in; `None` shows or
    /// hides them by this frame's zoom alone.
    pub bbo_fade: Option<&'a BboFade>,
    /// The market's clock, never held with the tape's window: what the
    /// book's age is read against. `None` says nothing of its age.
    pub now_ms: Option<i64>,
    /// The colours the current book's strip had last frame; `None` paints
    /// each frame's colours as they are.
    pub strip: Option<&'a StripGlide>,
}

/// Resting liquidity, coverage gaps and liquidity changes behind the candles,
/// in paint order. The frame's book is today's: a held tape keeps it off the
/// lane and draws its own past book there instead. Marks on `marks` where
/// each layer's stage ends.
#[must_use]
pub fn depth_layers(pass: &DepthPass<'_>, marks: &mut dyn StageMarks) -> Vec<SceneLayer> {
    let layers = named_depth_layers(pass, marks).into_iter();
    layers.map(|(_, layer)| layer).collect()
}

/// [`depth_layers`], each with the stage it is timed under.
pub(super) fn named_depth_layers(
    pass: &DepthPass<'_>,
    marks: &mut dyn StageMarks,
) -> Vec<(FrameStage, SceneLayer)> {
    depth_half(pass, None, marks)
}

/// One half of a pane whose halves have a frame each ([`sides`]).
#[derive(Clone, Copy)]
struct Half {
    side: LaneSide,
    /// Whether the candles, then the tape, show depth-only marks: decided once
    /// for the paint, each side on its own clock.
    depth_only: (bool, bool),
}

/// [`named_depth_layers`], or with `half` only what that half is about: a
/// memory of the other side is neither read nor moved on. Marks on either side
/// of the divider still come out, and the caller cuts them at it.
fn depth_half(
    pass: &DepthPass<'_>,
    half: Option<Half>,
    marks: &mut dyn StageMarks,
) -> Vec<(FrameStage, SceneLayer)> {
    let draws = |side: LaneSide| half.is_none_or(|half| half.side == side);
    let (trail, tape) = (draws(LaneSide::Trail), draws(LaneSide::Tape));
    let layout = pass.layout;
    let chart = layout.chart_rect;
    let held_lane = layout.lane_width_px * f32::from(!pass.tape_live);
    let depth = Some(chart.with_right(chart.right - held_lane));
    let book = RenderContext::new(
        &pass.frame.projection,
        layout.on_frame(pass.frame, Some(pass.price_range)),
        pass.style,
    )
    .with_clock(pass.kept.now_ms.filter(|_| pass.tape_live))
    .heat_frame();
    let book = FlowFrame {
        strip: pass.kept.strip.filter(|_| trail),
        ..book
    };
    let first = BboFade::default();
    let bbo = (tape.then(|| pass.kept.bbo_fade.unwrap_or(&first)))
        .and_then(|fade| fade.step(layout.lane_width_px, pass.frame.live_edge))
        .filter(|_| pass.bbo_lines);
    let mut layers = Layers::default();
    layers.mark(
        marks,
        FrameStage::HeatCells,
        heatmap_background(book, pass.pointer),
        depth,
    );
    let kept = KeptHeat {
        screen: pass.kept.screen,
        axis: pass.price_range,
    };
    if trail {
        let uncovered = uncovered_depth(layout, pass.frame, pass.style, kept);
        layers.mark(marks, FrameStage::Coverage, uncovered, depth);
        let replaced = replaced_heat(layout, pass.frame, pass.style, kept);
        layers.mark(marks, FrameStage::Coverage, replaced, depth);
    }
    if let Some(heat) = pass.kept.held.filter(|_| tape) {
        let tape = OrderflowRenderStyle {
            depth_layer: false,
            ..pass.style.clone()
        };
        let held_layout = layout.on_held(heat, Some(pass.price_range));
        let faded_in = match heat.fading.as_deref() {
            Some(fading) if fading.regrouped => 1.0 - fading.weight,
            _ => 1.0,
        };
        let arriving = OrderflowRenderStyle {
            heat_opacity: tape.heat_opacity * faded_in,
            ..tape.clone()
        };
        let held = RenderContext::new(&heat.projection, held_layout, &arriving).heat_frame();
        layers.mark(
            marks,
            FrameStage::HeatCells,
            heatmap_background(held, pass.pointer),
            None,
        );
        if let Some(fading) = &heat.fading {
            let faded = OrderflowRenderStyle {
                heat_opacity: tape.heat_opacity * fading.weight,
                ..tape.clone()
            };
            let on = layout.on_held(&fading.heat, Some(pass.price_range));
            let frame = RenderContext::new(&fading.heat.projection, on, &faded).heat_frame();
            let faded = if fading.regrouped {
                fading_bands(frame)
            } else {
                arriving_veil(frame, fading.weight)
            };
            layers.mark(marks, FrameStage::HeatCells, faded, None);
        }
        layers.mark(
            marks,
            FrameStage::BboLines,
            bbo.map(|view| bbo_lines(held, view)),
            None,
        );
    }
    layers.mark(
        marks,
        FrameStage::BboLines,
        bbo.map(|view| bbo_lines(book, view)),
        depth,
    );
    layers.mark(marks, FrameStage::LaneMarks, live_lane_marks(book), None);
    let cuts = pass.bubbles.map_or(&[][..], |painted| &painted.cuts);
    let zoom = (
        layout.viewport.px_per_bar(),
        layout.lane_width_px,
        pass.frame.live_edge,
    );
    let (on_candles, on_tape) = match (half, pass.kept.depth_only_zoom) {
        (Some(half), _) => half.depth_only,
        (None, Some(kept)) => kept.shows(zoom.0, zoom.1, zoom.2),
        (None, None) => DepthOnlyZoom::default().shows(zoom.0, zoom.1, zoom.2),
    };
    let depth_only = DepthOnlyMarks {
        tape_pt_per_s: tape_pt_per_s(zoom.1, zoom.2),
        on_candles,
        on_tape,
        pixels_per_point: pass.pixels_per_point,
    };
    let events = Some(liquidity_events(book, cuts, depth_only));
    layers.mark(marks, FrameStage::LiquidityEvents, events, depth);
    let kept = trail.then(|| kept_marks(pass.kept.screen, layout, pass.frame));
    for run in kept.into_iter().flatten() {
        let layout = marks_layout(&run, (layout, pass.price_range));
        let frame = RenderContext::new(&run.projection, layout, pass.style).heat_frame();
        let band = marks_band(&run, layout);
        let gaps = gap_layer(frame, pass.pointer);
        layers.mark(marks, FrameStage::LiquidityEvents, gaps, Some(band));
        let events = Some(liquidity_events(frame, &[], depth_only));
        layers.mark(marks, FrameStage::LiquidityEvents, events, Some(band));
    }
    layers.0
}

/// The marks kept for the bars on screen `frame` was not built over.
fn kept_marks(
    screen: &KeptScreen,
    layout: ProjectedLayout<'_>,
    frame: &VisibleOrderflow,
) -> Vec<KeptMarks> {
    let sides = uncovered_slots(layout, frame).into_iter();
    sides.flat_map(|slots| screen.marks(slots)).collect()
}

/// The tape's memories the bubbles place prints through, as the pane lends them.
#[derive(Clone, Copy)]
pub struct TapeMemory<'a> {
    pub dots: &'a RefCell<TapeDotMemory>,
    pub rebuilds: &'a dyn TapeProjector,
}

/// What the bubble pass draws from.
#[derive(Clone)]
pub struct BubblePass<'a> {
    pub frame: &'a VisibleOrderflow,
    /// The frame's layout, turned with the candles.
    pub layout: ProjectedLayout<'a>,
    /// The pane's style, before this pass's own changes.
    pub style: OrderflowRenderStyle,
    /// The candle axis's price range, the tape's prints are placed against.
    pub price_range: (f64, f64),
    /// The candles are tick bars, the only ones the candle gain is set on.
    pub tick_chart: bool,
    /// FLOW paints the history's executions in this pass's place.
    pub flow_replaces_history: bool,
    pub dot_rungs: &'a DotRungMemory,
    pub memory: TapeMemory<'a>,
    /// The pane draws a native tape beside its candles.
    pub native_tape: bool,
    /// The tape's right edge is live.
    pub tape_live: bool,
    /// What the worker read of a held tape, once the pane has it.
    pub past_tape: Option<&'a PastTape>,
    /// What the pane keeps on screen: its bubbles stay on the bars this frame
    /// was not built over.
    pub screen: &'a KeptScreen,
    /// The tape's last dots, carried onto this frame in place of a
    /// projection: a held tape moving, or one with no past tape yet, and any
    /// tape whose projection landed none of the dots it drew.
    pub carried: Option<Arc<CarriedTape>>,
    /// The native tape's clock.
    pub tape_edge: Option<LiveEdge>,
    /// `(from_ms, to_ms)` of each stretch the feed confirmed it never
    /// delivered, which the tape marks rather than leaves bare.
    pub feed_gaps: &'a [(i64, i64)],
    /// The tape this one replaces.
    pub outgoing: Option<Outgoing<'a>>,
}

/// A replaced tape on its way out.
#[derive(Clone, Copy)]
pub struct Outgoing<'a> {
    pub tape: &'a OutgoingTape,
    /// The share of the change left to show: one until the new tape is whole.
    pub weight: f32,
    /// The candles' bubbles still are its own: the new look owes them.
    pub candles: bool,
}

/// A tape as the pane last painted it, before another look.
pub struct OutgoingTape {
    pub frame: Arc<VisibleOrderflow>,
    pub style: OrderflowRenderStyle,
    /// It ran on its own clock.
    pub native: bool,
    /// Its newest print: later ones are the new tape's alone.
    pub until_ms: Option<i64>,
    /// What a tape held in the past was drawn from.
    pub past: Option<Arc<PastTape>>,
    /// The dots it drew, when it drew volume dots.
    pub carried: Option<Arc<CarriedTape>>,
}

/// `outgoing`'s bubbles on `pass`'s tape: its clock, its axis, its lane.
fn outgoing_tape(
    pass: &BubblePass<'_>,
    outgoing: &OutgoingTape,
    measure: &dyn TextMeasure,
    fold_glyph: &str,
) -> Vec<SceneLayer> {
    if outgoing.native && outgoing.frame.volume_dots.is_some() && outgoing.carried.is_none() {
        // It drew no dot.
        return vec![];
    }
    // A look with no tape of its own leaves the past: the old tape stays there.
    let past = outgoing.past.as_deref().filter(|_| pass.tape_live);
    let tape_edge = (past.map(|past| LiveEdge::new(past.end_ms, past.window_ms)))
        .or(pass.tape_edge)
        .or(pass.frame.live_edge);
    let old = BubblePass {
        frame: &outgoing.frame,
        layout: ProjectedLayout {
            first_bar_index: outgoing.frame.first_bar_index,
            slot_count: outgoing.frame.slot_count,
            ..pass.layout
        },
        style: outgoing.style.clone(),
        native_tape: outgoing.native,
        // Its marks move by their time, as a held tape's do.
        tape_live: !outgoing.native,
        past_tape: outgoing.past.as_deref(),
        carried: outgoing.carried.clone(),
        tape_edge,
        outgoing: None,
        ..pass.clone()
    };
    with_bubble_context(&old, None, |context, _| {
        aggression_bubbles(context, measure, fold_glyph)
    })
    .unwrap_or_default()
}

/// The part of the tape in `layers` past the instant `until_ms`, cut out of
/// them: prints no other tape shows, so they never wait for a crossfade.
fn newer_than(
    pass: &BubblePass<'_>,
    until_ms: Option<i64>,
    layers: &mut [SceneLayer],
) -> Vec<SceneLayer> {
    let lane = pass.layout.lane_rect();
    let edge = pass.tape_edge.or(pass.frame.live_edge);
    let Some((until, edge)) = until_ms.zip(edge).filter(|(_, edge)| edge.window_ms > 0) else {
        return vec![];
    };
    let ago = edge.now_ms.saturating_sub(until) as f64 / edge.window_ms as f64;
    if ago <= 0.0 {
        return vec![];
    }
    let geometry =
        TapeHorizontalGeometry::resolve(lane.width(), lane.height(), &pass.style.bubbles);
    let from = lane.left + geometry.x((1.0 - ago).max(0.0));
    let on_tape = layers.iter_mut().filter(|layer| layer.clip == Some(lane));
    let cut = on_tape.map(|layer| {
        let newer = SceneLayer {
            clip: Some(FlowRect { left: from, ..lane }),
            ..layer.clone()
        };
        layer.clip = Some(lane.with_right(from));
        newer
    });
    cut.collect()
}

/// Every mark `layers` paint on the tape `lane` at `opacity`; the candles' stay
/// as they are, or go when `alone`.
fn fade_tape(layers: &mut Vec<SceneLayer>, lane: FlowRect, opacity: f32, alone: bool) {
    layers.retain_mut(|layer| {
        if layer.clip.is_some_and(|clip| clip.left >= lane.left) {
            layer.prims.iter_mut().for_each(|prim| prim.fade(opacity));
            return true;
        }
        // The consumption trails of both panes are one mesh.
        for prim in &mut layer.prims {
            if let ScenePrim::Quads(quads) = prim {
                let on_tape = |quad: &Quad| quad.rect[0] >= lane.left;
                quads.0.retain(|quad| !alone || on_tape(quad));
                for quad in quads.0.iter_mut().filter(|quad| on_tape(quad)) {
                    quad.left = quad.left.gamma_multiply(opacity);
                    quad.right = quad.right.gamma_multiply(opacity);
                }
            }
        }
        if alone {
            (layer.prims)
                .retain(|prim| matches!(prim, ScenePrim::Quads(quads) if !quads.0.is_empty()));
        }
        !layer.prims.is_empty()
    });
}

/// The bubbles `pass` paints, placed once for the frame: the depth pass
/// carves around them ([`DepthPass::bubbles`]) and [`bubble_layers`] draws
/// them, so the tape is projected once and both read the same dots.
#[must_use]
pub fn painted_bubbles(pass: &BubblePass<'_>) -> PaintedBubbles {
    with_bubble_context(pass, None, |context, _| {
        super::bubbles::painted_bubbles(context)
    })
    .unwrap_or_default()
}

/// Factual aggressive prints over the candles, then a held tape's edge. A held
/// native tape draws the groups its pane keeps there.
/// `painted` is this frame's [`painted_bubbles`] of `pass`.
#[must_use]
pub fn bubble_layers(
    pass: &BubblePass<'_>,
    painted: &PaintedBubbles,
    measure: &dyn TextMeasure,
    fold_glyph: &str,
) -> Vec<SceneLayer> {
    bubble_half(pass, painted, (measure, fold_glyph), None)
}

/// [`bubble_layers`], or only what the half `side` is about, as
/// [`depth_half`] says.
fn bubble_half(
    pass: &BubblePass<'_>,
    painted: &PaintedBubbles,
    (measure, fold_glyph): (&dyn TextMeasure, &str),
    side: Option<LaneSide>,
) -> Vec<SceneLayer> {
    let held = !pass.tape_live && pass.native_tape;
    with_bubble_context(pass, Some(painted), |context, past| {
        // The bubbles that changed: those gone fade out, those new fade in,
        // and nothing else paints the new ones meanwhile.
        let bars = (side != Some(LaneSide::Tape)).then_some(pass.layout.total_bars);
        let shown = (pass.layout).slots_within(0..bars.unwrap_or(0), pass.layout.history_rect());
        let fades = pass.screen.fading_marks(shown);
        let arriving: BTreeSet<u64> = fades.iter().flat_map(MarksFade::arriving).collect();
        let settled = (!arriving.is_empty()).then(|| {
            let mut projection = context.projection.clone();
            retain_marks(&mut projection, |name| !arriving.contains(&name));
            projection
        });
        let now = RenderContext {
            projection: settled.as_ref().unwrap_or(context.projection),
            ..*context
        };
        let mut layers = aggression_bubbles(&now, measure, fold_glyph);
        if let Some(Outgoing {
            tape: outgoing,
            weight,
            candles,
        }) = pass.outgoing
            && (candles
                || (pass.layout.lane_left_x().is_some() && context.style.lane_aggression_layer))
        {
            let lane = pass.layout.lane_rect();
            let newer = newer_than(pass, outgoing.until_ms, &mut layers);
            fade_tape(&mut layers, lane, 1.0 - weight, candles);
            layers.extend(newer);
            let mut old = outgoing_tape(pass, outgoing, measure, fold_glyph);
            fade_tape(&mut old, lane, weight, !candles);
            layers.extend(old);
        }
        let sizes = painted.sizes_only();
        let drawn_before = |run: &KeptMarks| {
            let layout = marks_layout(run, (pass.layout, pass.price_range));
            let mut style = context.style.clone();
            // Dots a look without them replaced keep the scale they had.
            style.dot_sizing = (style.dot_sizing).or_else(|| {
                let scale = run.volume_dots.as_ref()?;
                pass.dot_rungs.sizing(scale, layout.chart_rect.height())
            });
            let kept = RenderContext::new(&run.projection, layout, &style)
                .with_tape_price_range(pass.price_range)
                .with_painted(Some(&sizes));
            aggression_bubbles(&kept, measure, fold_glyph)
        };
        // Over the bars this frame was not built over, the bubbles earlier
        // frames drew there stay until one replaces them.
        let kept = bars.map(|_| kept_marks(pass.screen, pass.layout, pass.frame));
        for mut run in kept.into_iter().flatten() {
            retain_marks(&mut run.projection, |name| !arriving.contains(&name));
            layers.extend(drawn_before(&run));
        }
        for fade in &fades {
            for (run, opacity) in [(&fade.gone, fade.weight), (&fade.came, 1.0 - fade.weight)] {
                let mut part = run.as_ref().map_or_else(Vec::new, &drawn_before);
                let prims = part.iter_mut().flat_map(|layer| &mut layer.prims);
                prims.for_each(|prim| prim.fade(opacity));
                layers.extend(part);
            }
        }
        if side == Some(LaneSide::Trail) {
            return layers;
        }
        let edge = context.tape_time.map(|(edge, _)| edge);
        layers.extend(if held {
            past_tape_edge(context.heat_frame(), edge, past)
        } else {
            averaged_book_label(context.heat_frame())
        });
        layers.extend(feed_gap_marks(context));
        layers
    })
    .unwrap_or_default()
}

/// `paint` over the bubble pass's context. A held tape without volume dots
/// draws the marks it has at the held end until the worker projects that end;
/// one with them draws the groups the pane keeps there. `None` for a held
/// tape with no clock.
fn with_bubble_context<R>(
    pass: &BubblePass<'_>,
    painted: Option<&PaintedBubbles>,
    paint: impl FnOnce(&RenderContext<'_>, Option<&PastTape>) -> R,
) -> Option<R> {
    let BubblePass {
        frame,
        layout,
        memory,
        ..
    } = pass;
    let mut style = pass.style.clone();
    // FLOW owns tick-candle executions even when the Tape lane is hidden.
    style.aggression_layer &= !pass.flow_replaces_history;
    style.bubbles.display_scale = style.bubbles.display_scale.painted(pass.tick_chart);
    style.dot_sizing = frame
        .volume_dots
        .as_ref()
        .and_then(|scale| pass.dot_rungs.sizing(scale, layout.chart_rect.height()));
    let held = !pass.tape_live && pass.native_tape;
    // A held tape moving, or a live one whose projection landed no dot.
    let carried = pass.carried.as_deref();
    let past = pass.past_tape.filter(|_| held);
    if held && past.is_none() && carried.is_none() && pass.tape_edge.is_none() {
        return None;
    }
    let projection = past.map_or(&*frame.projection, |past| &*past.projection);
    let moved = pass.tape_edge.filter(|edge| {
        let end = (edge.now_ms, edge.window_ms);
        let projected = past.is_some_and(|past| (past.end_ms, past.window_ms) == end);
        held && frame.volume_dots.is_none() && !projected
    });
    let moved = moved.map(|edge| {
        let lane_start_x = 1.0 - 1.0 / layout.slot_count.max(1) as f64;
        held_marks_at(projection, edge.now_ms, edge.window_ms, lane_start_x)
    });
    let projection = moved.as_ref().unwrap_or(projection);
    let grouped = held && frame.volume_dots.is_some();
    let context = RenderContext::new(projection, *layout, &style)
        .with_tape_price_range(pass.price_range)
        .with_tape_memory(memory.dots, frame.tape_overlay.as_ref().filter(|_| !held))
        .with_tape_rebuilds(
            (past.is_none() && !grouped).then_some((memory.rebuilds, &frame.projection)),
        )
        .with_past_tape(grouped.then_some(past))
        .with_carried(carried)
        .with_painted(painted)
        .with_feed_gaps(pass.feed_gaps);
    let context = match (pass.tape_edge, frame.volume_dots.as_ref()) {
        (Some(edge), Some(dots)) => context.with_tape_time(edge, dots.tape_window_ms),
        _ => context,
    };
    Some(paint(&context, past))
}

/// What the canvas's key is drawn from.
pub struct KeyPass<'a> {
    pub chart: FlowRect,
    pub lane_width_px: f32,
    pub style: OrderflowRenderStyle,
    /// The frame's price grouping, as a multiple of the book's tick.
    pub grouping_multiple: u32,
    /// What already owns the canvas's top-left corner, the key starts below.
    pub top_inset: f32,
    pub flow_replaces_history: bool,
    /// FLOW's tick regions the key keeps clear of.
    pub tick_regions: Option<&'a [FlowRegionVisual]>,
}

/// The canvas's compact key, cut to its area, and where it landed in that
/// area. FLOW has its own unboxed palette key, so beside it this one keeps
/// only the historical L2 entries, and it stays on the candles, off the tape.
/// A tape-only pane wears no Buy/Sell key: its bubbles' colours say it.
#[must_use]
pub fn flow_key(pass: KeyPass<'_>, measure: &dyn TextMeasure) -> Option<(SceneLayer, FlowRect)> {
    let KeyPass { mut style, .. } = pass;
    style.legend_top_inset = pass.top_inset;
    let tape_only = style.live_lane.tape_only;
    if pass.flow_replaces_history && !tape_only {
        style.aggression_layer = false;
        style.lane_aggression_layer = false;
    }
    let mut area = pass.chart;
    if pass.tick_regions.is_some() && !tape_only {
        area = area.with_right(area.right - pass.lane_width_px);
    }
    let multiple = pass.grouping_multiple;
    let key = compact_legend(&style, area, multiple, pass.tick_regions, measure)?;
    Some((super::layer(area, key.prims), key.footprint.intersect(area)))
}

/// A pass's layers, each cut to the pass's clip as well as its own.
#[derive(Default)]
struct Layers(Vec<(FrameStage, SceneLayer)>);

impl Layers {
    fn push(&mut self, stage: FrameStage, layer: Option<SceneLayer>, clip: Option<FlowRect>) {
        let Some(mut layer) = layer else {
            return;
        };
        if let Some(clip) = clip {
            layer.clip = Some(layer.clip.map_or(clip, |own| clip.intersect(own)));
        }
        self.0.push((stage, layer));
    }

    /// [`Self::push`], then mark `stage` ended with the layer's primitives.
    fn mark(
        &mut self,
        marks: &mut dyn StageMarks,
        stage: FrameStage,
        layer: Option<SceneLayer>,
        clip: Option<FlowRect>,
    ) {
        // A mesh counts its quads: the heat is one mesh of thousands.
        let primitives = layer.as_ref().map_or(0, |layer| {
            (layer.prims.iter())
                .map(|prim| match prim {
                    ScenePrim::Quads(quads) => quads.0.len(),
                    _ => 1,
                })
                .sum()
        });
        self.push(stage, layer, clip);
        marks.ended(stage, Some(primitives));
    }
}
