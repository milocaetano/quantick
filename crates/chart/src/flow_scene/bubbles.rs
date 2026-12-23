//! The aggression layer as a scene: one bubble per clustered print, the
//! consumption trails behind them, the factual tape's path and each bubble's
//! label.
//!
//! A print that aligned with a resting-liquidity reduction is drawn eating the
//! wall, at the exact price level, with a short glow leaking into the consumed
//! (later) side. That keeps the "aggression consuming the book" legible even
//! when price is going sideways and the prints stack into a horizontal band.

use super::bubble::{
    BubbleColors, BubbleMark, bubble, bubble_radius, inside_right_edge, style_colors,
    trail_half_height, trail_rect,
};
use super::context::RenderContext;
use super::lane::tape_path;
use super::layer;
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::indicator_scene::SceneLayer;
use quantick_appearance::scene::{Align, Ink, Quads, ScenePrim, TextMeasure, TextRun};
use quantick_appearance::{FontRole, Token};
use quantick_orderflow::config::painting::label_font_px;
use quantick_orderflow::config::theme::{OrderflowRenderStyle, finite_unit};
use quantick_orderflow::projection::{
    TapeBubbleDisplay, TapeDotFrame, TapeDotGeometry, TapeFrameInputs, TapeHorizontalGeometry,
};
use quantick_orderflow::{AggressionPrimitive, BubbleStyle, DotSizing};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;
use std::sync::Arc;

/// How far a laid-out label may spill past the radius before it is dropped.
/// Wider than tall: a bubble is a circle, and text is a horizontal band across
/// its middle, where there is more room.
pub const LABEL_MAX_WIDTH_SCALE: f32 = 1.78;
/// See [`LABEL_MAX_WIDTH_SCALE`].
pub const LABEL_MAX_HEIGHT_SCALE: f32 = 1.45;
/// Drop shadow that keeps a label legible over any fill colour.
pub const LABEL_SHADOW_OFFSET_PX: [f32; 2] = [1.0, 1.0];

/// The pass's style, factual-tape switch, tape geometry and tape frame.
struct Resolved {
    style: OrderflowRenderStyle,
    factual_tape: bool,
    tape_geometry: TapeHorizontalGeometry,
    merged: Option<Arc<TapeDotFrame>>,
}

/// Where a bubble that ate liquidity is painted: the depth pass carves the
/// re-stacked wall around it there, so the gap follows the dot on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BubbleCut {
    pub center: [f32; 2],
    /// The painted radius, display gain included.
    pub radius: f32,
    /// The pane the bubble is clipped to.
    pub pane: FlowRect,
}

/// The bubbles a frame paints, placed once ([`super::pane::painted_bubbles`])
/// for the two passes that read them: the depth pass carves around them
/// under the candles, the bubble pass draws them over.
#[derive(Default)]
pub struct PaintedBubbles {
    tape: Option<Arc<TapeDotFrame>>,
    /// Each painted bubble that ate liquidity, in paint order.
    pub cuts: Vec<BubbleCut>,
    /// The quantities a full dot stands for, on the lane then on the candles.
    fulls: Option<(Decimal, Decimal)>,
}

impl PaintedBubbles {
    /// The factual tape's dots, as placed for this frame.
    #[must_use]
    pub fn tape(&self) -> Option<&Arc<TapeDotFrame>> {
        self.tape.as_ref()
    }

    /// No tape, and dots sized as this frame's: for the marks of bars this
    /// frame was not built over, drawn beside it.
    #[must_use]
    pub(super) fn sizes_only(&self) -> Self {
        Self {
            fulls: self.fulls,
            ..Self::default()
        }
    }
}

fn contains(rect: FlowRect, [x, y]: [f32; 2]) -> bool {
    rect.left <= x && x <= rect.right && rect.top <= y && y <= rect.bottom
}

fn resolve_pass(context: &RenderContext<'_>) -> Resolved {
    let mut style = context.style.sanitized();
    let dots = context.projection.volume_dots;
    // The frame's own tape, never the switch: tape off keeps the tick chart.
    let factual_tape = dots && style.dot_sizing.is_some_and(|sizing| sizing.native_tape);
    let tape_rect = context.layout.lane_rect();
    let tape_geometry =
        TapeHorizontalGeometry::resolve(tape_rect.width(), tape_rect.height(), &style.bubbles);
    let fixed_tape_size = style.dot_sizing.is_some_and(|sizing| {
        sizing
            .tape_display_full_quantity(&style.bubbles, &style.live_lane)
            .is_some()
    });
    if factual_tape && !fixed_tape_size && style.bubbles.viewport_scale.is_none() {
        style.bubbles.max_radius = tape_geometry.max_radius;
    }
    let merged = factual_tape
        .then(|| {
            if let Some(painted) = context.painted {
                return painted.tape.clone();
            }
            let geometry = TapeDotGeometry {
                left_x: 1.0 - 1.0 / context.layout.slot_count.max(1) as f64,
                right_x: 1.0,
                width_px: tape_geometry.span_px,
                height_px: context.layout.chart_rect.height(),
            };
            project_tape(context, &style, geometry).map(Arc::new)
        })
        .flatten();
    if let Some(frame) = &merged {
        // Clearance changes disc area uniformly, never the configured time inset.
        style.bubbles.max_radius = frame.max_radius;
    }
    Resolved {
        style,
        factual_tape,
        tape_geometry,
        merged,
    }
}

/// The factual tape's frame: from its rebuilds, the groups kept of a held
/// past or the marks.
fn project_tape(
    context: &RenderContext<'_>,
    style: &OrderflowRenderStyle,
    geometry: TapeDotGeometry,
) -> Option<TapeDotFrame> {
    let (time, prices) = (context.tape_time, context.tape_prices);
    if let (Some(carried), Some((edge, _)), Some(prices)) = (context.carried, time, prices) {
        let marks: Vec<_> = context
            .bubbles()
            .filter(|mark| !mark.live)
            .cloned()
            .collect();
        let clock = (edge.now_ms, edge.window_ms);
        return Some(carried.onto(clock, prices, geometry.left_x, &marks));
    }
    // The live tape, which carries its rebuilds: it chooses its own
    // marks, and reads none of them when its work runs elsewhere.
    if let (Some((rebuilds, projection)), Some(memory)) =
        (context.tape_rebuilds, context.tape_memory)
    {
        return rebuilds.project(
            memory,
            TapeFrameInputs {
                projection,
                bubbles: context.style,
                style,
                geometry,
                time,
                prices,
                overlay: context.tape_overlay,
            },
        );
    }
    if let (Some(past), Some(memory)) = (context.past_tape, context.tape_memory) {
        return quantick_orderflow::projection::project_past_tape_frame(
            &mut memory.borrow_mut(),
            past,
            style,
            geometry,
            time,
            prices,
        );
    }
    let marks = if context.bubbles().count() == context.projection.aggressions.len() {
        std::borrow::Cow::Borrowed(context.projection.aggressions.as_slice())
    } else {
        std::borrow::Cow::Owned(context.bubbles().cloned().collect::<Vec<_>>())
    };
    let mut memory = context.tape_memory.map(std::cell::RefCell::borrow_mut);
    quantick_orderflow::projection::project_tape_frame_with_overlay(
        marks,
        memory.as_deref_mut(),
        style,
        geometry,
        time,
        prices,
        context.projection.tape_facts.as_deref(),
        context.tape_overlay.map(|overlay| &**overlay),
    )
}

/// What sizes the dots of a frame that draws volume dots.
struct DotSizes {
    sizing: DotSizing,
    fulls: (Decimal, Decimal),
    display: Option<TapeBubbleDisplay>,
}

/// One frame's bubble placement: where each print lands, how big it is and
/// which pane clips it.
struct Placement<'a> {
    context: &'a RenderContext<'a>,
    resolved: Resolved,
    dots: bool,
    /// The factual-tape dots keep the native inset whatever the book shares.
    dot_layout: ProjectedLayout<'a>,
    /// The projection's own marks onto the axis painted now, as its book is
    /// ([`ProjectedLayout::on_frame`]); the tape's are placed there already.
    mark_layout: ProjectedLayout<'a>,
    sizes: Option<DotSizes>,
    /// `(min, max)` radii of the lane, then of the candles.
    radii: [(f32, f32); 2],
    side_offset: f32,
    /// The lean is toward the dominant side's book half — a price direction,
    /// so it mirrors with the chart like `side_offset_y` does.
    lean_sign: f32,
}

impl<'a> Placement<'a> {
    fn new(context: &'a RenderContext<'a>) -> Self {
        let resolved = resolve_pass(context);
        let dots = context.projection.volume_dots;
        let bubbles = &resolved.style.bubbles;
        let live_lane = &resolved.style.live_lane;
        let dot_layout = ProjectedLayout {
            tape_geometry: Some(resolved.tape_geometry),
            ..context.layout
        };
        let time = context.layout.transform.time_only();
        let mark_transform = context
            .tape_prices
            .and_then(|axis| Some((axis.low.to_f64()?, axis.high.to_f64()?)))
            .map_or(time, |axis| time.onto_axis(context.projection, axis));
        let mut placement = Self {
            context,
            dots,
            dot_layout,
            mark_layout: context.layout.with_transform(mark_transform),
            sizes: None,
            // The live lane has room the compressed history does not, which is
            // the whole reason it gets a radius range of its own (volume dots
            // excepted).
            radii: [
                live_lane.pane_radii(bubbles, true, dots),
                live_lane.pane_radii(bubbles, false, dots),
            ],
            side_offset: bubbles.side_offset_for(dots),
            lean_sign: if context.layout.inverted { 1.0 } else { -1.0 },
            resolved,
        };
        placement.sizes = placement.dot_sizes();
        placement
    }

    /// The marks this pass draws: the tape frame's, or the projection's.
    fn marks(&self) -> impl Iterator<Item = &AggressionPrimitive> {
        let merged = &self.resolved.merged;
        merged.iter().flat_map(|frame| &frame.marks).chain(
            self.context
                .bubbles()
                .take(if merged.is_none() { usize::MAX } else { 0 }),
        )
    }

    fn live_tape(&self, trade: &AggressionPrimitive) -> bool {
        self.resolved.factual_tape && trade.live
    }

    fn center_at(&self, trade: &AggressionPrimitive) -> [f32; 2] {
        let layout = &self.context.layout;
        [
            if self.live_tape(trade) {
                self.dot_layout.with_lane_only().x(trade.x)
            } else {
                layout.x(trade.x)
            },
            if self.resolved.merged.is_none() {
                self.mark_layout.y_unclamped(trade.y)
            } else {
                layout.y_unclamped(trade.y)
            },
        ]
    }

    fn pane_at(&self, trade: &AggressionPrimitive) -> FlowRect {
        if self.live_tape(trade) {
            self.context.layout.lane_rect()
        } else {
            self.context.layout.pane(trade.x)
        }
    }

    fn dot_sizes(&self) -> Option<DotSizes> {
        let style = &self.resolved.style;
        let bubbles = &style.bubbles;
        let sizing = style.dot_sizing.filter(|_| self.dots)?;
        let shown: Vec<_> = self
            .marks()
            .filter(|trade| contains(self.pane_at(trade), self.center_at(trade)))
            .collect();
        let painted = self.context.painted.and_then(|painted| painted.fulls);
        let mut fulls = painted.unwrap_or_else(|| sizing.pane_fulls(&shown));
        if let Some(frame) = &self.resolved.merged {
            fulls.0 = frame.full_quantity;
        }
        let tape_geometry = self.resolved.tape_geometry;
        let context = self.context;
        let display = self
            .resolved
            .factual_tape
            .then(|| {
                TapeBubbleDisplay::resolve(
                    bubbles,
                    shown.iter().copied(),
                    context.tape_time.map_or(f64::NAN, |(edge, _)| {
                        f64::from(tape_geometry.span_px) / edge.window_ms as f64
                    }),
                    context.tape_prices.map_or(f64::NAN, |prices| {
                        f64::from(context.layout.chart_rect.height())
                            / (prices.high - prices.low).to_f64().unwrap_or(0.0)
                    }),
                    tape_geometry.max_radius,
                )
            })
            .flatten();
        Some(DotSizes {
            sizing,
            fulls,
            display,
        })
    }

    /// `(size, radius)` before the display gain.
    fn base_drawn(&self, trade: &AggressionPrimitive) -> (f32, f32) {
        let style = &self.resolved.style;
        match &self.sizes {
            Some(DotSizes {
                display: Some(display),
                ..
            }) if trade.live => display.draw(trade.quantity),
            Some(sizes) => sizes
                .sizing
                .draw(&style.bubbles, &style.live_lane, trade, sizes.fulls),
            None => {
                let (min, max) = self.radii[usize::from(!trade.live)];
                (trade.size, bubble_radius(trade.size, min, max))
            }
        }
    }

    fn drawn(&self, trade: &AggressionPrimitive) -> (f32, f32) {
        let (size, radius) = self.base_drawn(trade);
        let scale = self.resolved.style.bubbles.display_scale.sanitized();
        // The factual tape magnifies only as far as its NOW inset holds.
        let gain = if self.live_tape(trade) {
            self.resolved.tape_geometry.display_gain
        } else if trade.live {
            scale.tape
        } else {
            scale.candle
        };
        (size, radius * gain)
    }

    /// Legacy dots keep their edge clamp. Factual tape dots use the common
    /// inset, so the forming dot remains whole at NOW and closed dots
    /// continue to move linearly with their execution times.
    fn center_of(&self, trade: &AggressionPrimitive) -> Option<[f32; 2]> {
        let [mut x, y] = self.center_at(trade);
        let lean = (finite_unit(trade.buy_share) - 0.5) * 2.0;
        let pane = self.pane_at(trade);
        if !contains(pane, [x, y]) {
            return None;
        }
        if self.dots && !self.resolved.factual_tape {
            x = inside_right_edge(x, self.base_drawn(trade).1, pane.right);
        }
        Some([x, y + self.lean_sign * lean * self.side_offset])
    }
}

/// The bubbles `context` paints, placed: the tape's dot frame, and a cut
/// centred on each painted bubble that ate liquidity, at its painted radius.
/// A reduction whose bubble is not painted cuts nothing. A tape whose book
/// is averaged over time keeps no instant's wall to cut.
pub(super) fn painted_bubbles(context: &RenderContext<'_>) -> PaintedBubbles {
    if !context.style.aggression_layer && !context.style.lane_aggression_layer {
        return PaintedBubbles::default();
    }
    let placement = Placement::new(context);
    let averaged = placement.resolved.style.live_lane.depth_time_averaging;
    let on_tape =
        |trade: &AggressionPrimitive| placement.live_tape(trade) || context.layout.in_lane(trade.x);
    let cuts = placement
        .marks()
        .filter(|trade| trade.matched_fraction > 0.0 || !trade.liquidity_event_ids.is_empty())
        .filter(|trade| !(averaged && on_tape(trade)))
        .filter_map(|trade| {
            Some(BubbleCut {
                center: placement.center_of(trade)?,
                radius: placement.drawn(trade).1,
                pane: placement.pane_at(trade),
            })
        })
        .collect();
    PaintedBubbles {
        tape: placement.resolved.merged.clone(),
        cuts,
        fulls: placement.sizes.as_ref().map(|sizes| sizes.fulls),
    }
}

/// Clustered factual executions over the candle layer, as the layers to paint
/// in order. `fold_glyph` marks a folded bubble's count in its label.
#[must_use]
pub fn aggression_bubbles(
    context: &RenderContext<'_>,
    measure: &dyn TextMeasure,
    fold_glyph: &str,
) -> Vec<SceneLayer> {
    // Off on *both* panes, this pass has nothing to do: the frame still
    // carries every cluster (the strip reads them), so without this it would
    // clip, sanitize and walk up to `max_aggression_primitives` marks per
    // frame to draw none of them. One pane still drawing keeps the pass —
    // dropping out on the candles' switch alone would blank the tape with it.
    if !context.style.aggression_layer && !context.style.lane_aggression_layer {
        return vec![];
    }
    let placement = Placement::new(context);
    let colors = style_colors(&placement.resolved.style);
    let mut layers = vec![];
    // A bubble is a disc, not a rect, so its own pane has to clip it: keeping
    // the *centre* inside the pane still lets a fat radius (and its label)
    // spill across the divider, which is exactly the two charts drawing into
    // each other. One clip per pane, picked per print.
    let history = context.layout.history_rect();
    let lane = if context.layout.lane_left_x().is_some() {
        context.layout.lane_rect()
    } else {
        history
    };
    if placement.resolved.factual_tape {
        let centers = placement
            .marks()
            .filter(|trade| trade.live)
            .map(|trade| placement.center_at(trade));
        let gaps = super::lane::feed_gap_spans(context);
        layers.push(layer(lane, tape_path(centers, &gaps)));
    }
    if let Some(trail) = trails(&placement, &colors) {
        layers.push(layer(context.layout.chart_rect, vec![trail]));
    }
    let clip_for = |trade: &AggressionPrimitive| {
        if placement.live_tape(trade) || context.layout.in_lane(trade.x) {
            lane
        } else {
            history
        }
    };
    let bubbles = &placement.resolved.style.bubbles;
    for trade in placement.marks() {
        let Some(center) = placement.center_of(trade) else {
            continue;
        };
        let clip = clip_for(trade);
        if layers.last().and_then(|last| last.clip) != Some(clip) {
            layers.push(layer(clip, vec![]));
        }
        if let Some(open) = layers.last_mut() {
            let drawn = placement.drawn(trade);
            mark(&mut open.prims, (bubbles, &colors), trade, center, drawn);
            label(
                &mut open.prims,
                measure,
                fold_glyph,
                (bubbles, &colors),
                trade,
                center,
                drawn.1,
            );
        }
    }
    layers
}

/// The consumption trails behind the bubbles, so a bubble's own fill never
/// hides them; one mesh for every print that ate liquidity.
fn trails(placement: &Placement<'_>, colors: &BubbleColors) -> Option<ScenePrim> {
    let bubbles = &placement.resolved.style.bubbles;
    if bubbles.trail_length <= 0.0 {
        return None;
    }
    let mut quads = Quads::default();
    let fade = colors.trail.gamma_multiply(bubbles.trail_opacity);
    for trade in placement.marks() {
        if trade.matched_fraction <= 0.0 && trade.liquidity_event_ids.is_empty() {
            continue;
        }
        let Some(center) = placement.center_of(trade) else {
            continue;
        };
        let pane = placement.pane_at(trade);
        let half_height = trail_half_height(placement.drawn(trade).1);
        let [x0, y0, x1, y1] = trail_rect(center, half_height, bubbles.trail_length, pane.right);
        let cut = FlowRect {
            left: x0,
            top: y0,
            right: x1,
            bottom: y1,
        }
        .intersect(pane);
        let rect = [cut.left, cut.top, cut.right, cut.bottom];
        quads.gradient_rect(
            rect,
            fade,
            quantick_appearance::PremultipliedRgba::from_premultiplied([0; 4]),
        );
    }
    (!quads.0.is_empty()).then_some(ScenePrim::Quads(quads))
}

/// One aggression mark drawn `(size, radius)` at `center`.
fn mark(
    prims: &mut Vec<ScenePrim>,
    (bubbles, colors): (&BubbleStyle, &BubbleColors),
    trade: &AggressionPrimitive,
    center: [f32; 2],
    (size, radius): (f32, f32),
) {
    let linked_reduction = trade.matched_fraction > 0.0 || !trade.liquidity_event_ids.is_empty();
    bubble(
        prims,
        BubbleMark {
            center,
            radius,
            side: trade.side,
            size,
            matched: linked_reduction.then_some(trade.matched_fraction),
            buy_share: trade.buy_share,
            folded: trade.folded_marks,
        },
        bubbles,
        colors,
    );
}

/// The quantity and count inside a bubble, when they fit it.
fn label(
    prims: &mut Vec<ScenePrim>,
    measure: &dyn TextMeasure,
    fold_glyph: &str,
    (bubbles, colors): (&BubbleStyle, &BubbleColors),
    trade: &AggressionPrimitive,
    [cx, cy]: [f32; 2],
    radius: f32,
) {
    // A NaN radius is no radius: it labels nothing, as `>=` always read.
    if radius.is_nan() || radius < bubbles.label_min_radius {
        return;
    }
    let Some(text) = crate::flow_words::labels::bubble_label(
        trade.quantity,
        trade.trade_count,
        trade.folded_marks,
        bubbles.show_quantity_labels,
        bubbles.show_trade_count,
        fold_glyph,
    ) else {
        return;
    };
    let size = label_font_px(radius);
    let [width, height] = measure.measure(&text, FontRole::ChartLabel, size);
    if width > radius * LABEL_MAX_WIDTH_SCALE || height > radius * LABEL_MAX_HEIGHT_SCALE {
        return;
    }
    let at = [cx - width / 2.0, cy - height / 2.0];
    let run = |at, ink| TextRun {
        at,
        text: text.clone(),
        ink,
        align: Align::TopLeft,
        font: FontRole::ChartLabel,
        size,
    };
    let [dx, dy] = LABEL_SHADOW_OFFSET_PX;
    let shadow = Ink::Token(Token::QuantityShadow, 1.0);
    prims.push(ScenePrim::Text(run([at[0] + dx, at[1] + dy], shadow)));
    prims.push(ScenePrim::Text(run(at, Ink::Rgba(colors.text))));
}
