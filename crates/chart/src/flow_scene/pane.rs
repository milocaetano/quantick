//! The order-flow pane's paint passes, composed from its scenes: which layers
//! the depth pass, the bubble pass and the key draw, in which order and under
//! which clip.
//!
//! The pane hands in its frame, its render style and what its state says: a
//! held tape, the tape's memories, FLOW replacing the history. Every choice
//! about what is drawn where is made here; the window's scene painter only
//! blits the layers.

use std::cell::RefCell;
use std::sync::Arc;

use quantick_appearance::scene::{ScenePrim, TextMeasure};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::frame_stages::{FrameStage, StageMarks};
use quantick_orderflow::kept_screen::{KeptMarks, KeptScreen};
use quantick_orderflow::projection::{
    CarriedTape, HeldHeat, PastTape, TapeDotMemory, held_marks_at,
};
use quantick_orderflow::{DotRungMemory, LiveEdge};

use super::bbo_lines::{BboFade, bbo_lines};
use super::bubbles::{PaintedBubbles, aggression_bubbles};
use super::context::{RenderContext, TapeProjector};
use super::heatmap::{arriving_veil, fading_bands, gap_layer, heatmap_background};
use super::kept_bars::{Handover, crossfaded, marks_band, marks_layout, slots_band};
use super::lane::{feed_gap_marks, live_lane_marks, past_tape_edge};
use super::legend::compact_legend;
use super::liquidity_events::{DepthOnlyMarks, DepthOnlyZoom, liquidity_events};
use super::uncovered::{KeptHeat, replaced_heat, uncovered_depth, uncovered_slots};
use crate::flow_execution::FlowRegionVisual;
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::indicator_scene::SceneLayer;

/// Every layer an order-flow pane paints. One cannot be painted without a
/// name here, nor named without saying who keeps it on screen
/// ([`Self::kept_by`]), which the owner test holds it to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowLayer {
    CandleHeat,
    /// The candles' heat on bars the frame lacks, and what it replaced.
    KeptHeat,
    CandleGaps,
    CandleBubbles,
    Reductions,
    TapeHeat,
    BestPrices,
    LaneMarks,
}

/// Who keeps a layer on screen where the frame has none of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptBy {
    /// [`KeptScreen`]: every bar once drawn stays until it is replaced.
    Screen,
    /// The tape's own past heat and carried dots.
    Tape,
    /// Nobody: it says something about now alone.
    Nobody,
}

impl FlowLayer {
    pub const ALL: [Self; 8] = [
        Self::CandleHeat,
        Self::KeptHeat,
        Self::CandleGaps,
        Self::CandleBubbles,
        Self::Reductions,
        Self::TapeHeat,
        Self::BestPrices,
        Self::LaneMarks,
    ];

    /// Who keeps this layer on screen.
    #[must_use]
    pub fn kept_by(self) -> KeptBy {
        match self {
            Self::CandleHeat
            | Self::KeptHeat
            | Self::CandleGaps
            | Self::CandleBubbles
            | Self::Reductions => KeptBy::Screen,
            Self::TapeHeat | Self::BestPrices => KeptBy::Tape,
            Self::LaneMarks => KeptBy::Nobody,
        }
    }

    /// The frame stage its paint is timed under.
    fn stage(self) -> FrameStage {
        match self {
            Self::CandleHeat | Self::TapeHeat => FrameStage::HeatCells,
            Self::KeptHeat => FrameStage::Coverage,
            Self::CandleGaps | Self::Reductions => FrameStage::LiquidityEvents,
            Self::CandleBubbles => FrameStage::Bubbles,
            Self::BestPrices => FrameStage::BboLines,
            Self::LaneMarks => FrameStage::LaneMarks,
        }
    }
}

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

/// [`depth_layers`], each named.
pub(super) fn named_depth_layers(
    pass: &DepthPass<'_>,
    marks: &mut dyn StageMarks,
) -> Vec<(FlowLayer, SceneLayer)> {
    let layout = pass.layout;
    let chart = layout.chart_rect;
    let held_lane = layout.lane_width_px * f32::from(!pass.tape_live);
    let depth = Some(chart.with_right(chart.right - held_lane));
    let book = RenderContext::new(
        &pass.frame.projection,
        layout.on_frame(pass.frame, Some(pass.price_range)),
        pass.style,
    )
    .with_current_book_live(pass.frame.current_book_live)
    .heat_frame();
    let bbo = (pass.kept.bbo_fade)
        .unwrap_or(&BboFade::default())
        .step(layout.lane_width_px, pass.frame.live_edge)
        .filter(|_| pass.bbo_lines);
    let mut layers = Layers::default();
    layers.mark(
        marks,
        FlowLayer::CandleHeat,
        heatmap_background(book, pass.pointer),
        depth,
    );
    let kept = KeptHeat {
        screen: pass.kept.screen,
        axis: pass.price_range,
    };
    let uncovered = uncovered_depth(layout, pass.frame, pass.style, kept);
    layers.mark(marks, FlowLayer::KeptHeat, uncovered, depth);
    let replaced = replaced_heat(layout, pass.frame, pass.style, kept);
    layers.mark(marks, FlowLayer::KeptHeat, replaced, depth);
    if let Some(heat) = pass.kept.held {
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
            FlowLayer::TapeHeat,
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
            layers.mark(marks, FlowLayer::TapeHeat, faded, None);
        }
        layers.mark(
            marks,
            FlowLayer::BestPrices,
            bbo.map(|view| bbo_lines(held, view)),
            None,
        );
    }
    layers.mark(
        marks,
        FlowLayer::BestPrices,
        bbo.map(|view| bbo_lines(book, view)),
        depth,
    );
    layers.mark(marks, FlowLayer::LaneMarks, live_lane_marks(book), None);
    let cuts = pass.bubbles.map_or(&[][..], |painted| &painted.cuts);
    let zoom = (
        layout.viewport.px_per_bar(),
        layout.lane_width_px,
        pass.frame.live_edge,
    );
    let (on_candles, on_tape) = match pass.kept.depth_only_zoom {
        Some(kept) => kept.shows(zoom.0, zoom.1, zoom.2),
        None => DepthOnlyZoom::default().shows(zoom.0, zoom.1, zoom.2),
    };
    let depth_only = DepthOnlyMarks {
        on_candles,
        on_tape,
        pixels_per_point: pass.pixels_per_point,
    };
    let events = Some(liquidity_events(book, cuts, depth_only));
    layers.mark(marks, FlowLayer::Reductions, events, depth);
    for run in kept_marks(pass.kept.screen, layout, pass.frame) {
        let layout = marks_layout(&run, (layout, pass.price_range));
        let frame = RenderContext::new(&run.projection, layout, pass.style).heat_frame();
        let band = marks_band(&run, layout);
        let gaps = gap_layer(frame, pass.pointer);
        layers.mark(marks, FlowLayer::CandleGaps, gaps, Some(band));
        let events = Some(liquidity_events(frame, &[], depth_only));
        layers.mark(marks, FlowLayer::Reductions, events, Some(band));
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
    let held = !pass.tape_live && pass.native_tape;
    with_bubble_context(pass, Some(painted), |context, past| {
        let mut layers = aggression_bubbles(context, measure, fold_glyph);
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
        for run in kept_marks(pass.screen, pass.layout, pass.frame) {
            layers.extend(drawn_before(&run));
        }
        let shown =
            (pass.layout).slots_within(0..pass.layout.total_bars, pass.layout.history_rect());
        let replaced = (pass.screen.fading_marks(shown).iter())
            .map(|fade| {
                let drawn = |run: &Option<KeptMarks>| run.as_ref().map(&drawn_before);
                let parts = [
                    (drawn(&fade.stayed), 1.0),
                    (drawn(&fade.gone), fade.weight),
                    (drawn(&fade.came), 1.0 - fade.weight),
                ];
                let parts = parts.into_iter();
                Handover {
                    band: slots_band(&fade.slots, pass.layout),
                    parts: parts
                        .map(|(on, part)| (on.unwrap_or_default(), part))
                        .collect(),
                }
            })
            .collect();
        layers = crossfaded(layers, replaced);
        let edge = context.tape_time.map(|(edge, _)| edge);
        let retained = held.then(|| past.and_then(|past| past.retained_from_ms));
        layers.extend(past_tape_edge(context.heat_frame(), edge, retained));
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
struct Layers(Vec<(FlowLayer, SceneLayer)>);

impl Layers {
    fn push(&mut self, on: FlowLayer, layer: Option<SceneLayer>, clip: Option<FlowRect>) {
        let Some(mut layer) = layer else {
            return;
        };
        if let Some(clip) = clip {
            layer.clip = Some(layer.clip.map_or(clip, |own| clip.intersect(own)));
        }
        self.0.push((on, layer));
    }

    /// [`Self::push`], then mark `on`'s stage ended with the layer's
    /// primitives.
    fn mark(
        &mut self,
        marks: &mut dyn StageMarks,
        on: FlowLayer,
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
        self.push(on, layer, clip);
        marks.ended(on.stage(), Some(primitives));
    }
}
