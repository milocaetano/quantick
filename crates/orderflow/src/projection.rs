//! Renderer-independent projection of RLE history into normalized primitives.

use std::collections::BTreeMap;
use std::sync::Arc;

use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive as _;

use super::config::{DisplayGrouping, HeatmapConfig, IntensityMode};
use super::grouping::{EffectiveGrouping, GroupedLiquidity, GroupingWindow, sweep_grouped_runs};
use super::history::{LiquidityHistory, RestingSide};
pub use super::interaction::LiquidityEvidence;
use super::interaction::{LiquidityEvent, correlate_liquidity, liquidity_events};
use super::timeline::BarTimeline;

mod bbo_lines;
mod candle_dots;
mod constants;
mod depth_display;
pub use depth_display::{
    GapMarks, current_book_preview, depth_caption, depth_cell_slots, forward_book_preview,
    gap_label, gap_marks_bounds,
};
mod dots;
pub mod flow_tape;
mod fold;
mod heat_cells;
mod lane_heat;
mod lane_shift;
mod model;
mod past_heat;
mod past_tape;
mod pending;
mod pending_overlay;
mod price_shift;
mod reduction_band;
mod tape;
mod tape_display;
mod tape_frame;
mod tape_geometry;
mod tape_group;
mod tape_memory;
mod tape_rebuild;
mod tape_rebuild_thread;
mod tape_reuse;
mod tape_seal;
mod tiers;

pub use bbo_lines::{
    BboLine, BboPath, BboStroke, StepPoint, bbo_hidden_caption, bbo_lines, bbo_outward_offset_px,
    bbo_strokes, bbo_zoom_needed, decimate_columns, past_bbo_lines, project_bbo_paths,
};
pub use candle_dots::{
    CandleDot, CandleDotFrame, CandleDotGrid, CandleDotView, CandleFootprint,
    CandleFootprintSource, CandleGroupMemory, project_candle_dots,
};
pub use constants::{
    CANDLE_GROUP_HOLD_BAND, CANDLE_GROUP_MIN_WIDTH_PX, CANDLE_MARK_MAX_RADIUS_PX,
    DOT_LEVEL_LADDER_TICKS, DOT_WINDOW_CELL_PX, DOT_WINDOW_LADDER_MS, FRAME_WORK_BUDGET,
    MAX_PAST_BLOCKS, MIN_DOT_RADIUS_PX, PAST_PRICE_SPAN_BAND,
};
pub(crate) use dots::native_grouping;
pub use dots::{
    DotRungMemory, DotScale, DotSizing, DotZoom, PaneGeometry, VolumeDots, candle_dot_px,
    dot_level_ticks, dot_radius_range, dot_window_ms, hold_rung, lane_bars, tape_price_range,
};
pub use lane_heat::{
    BOOK_CARRY_MAX_MS, BookCarry, CARRIED_BOOK_ALPHA, LaneFold, book_carry, book_is_current,
};
pub use lane_shift::LaneShift;
pub use model::{
    AggressionPrimitive, BEFORE_CAPTURE, BOOK_BEYOND_LEAD, BOOK_NOT_CURRENT, BOOK_PENDING,
    BookSource, CellHitContext, FlowCellHit, FrameEvents, GapPrimitive, HISTORY_EVICTED,
    HeatmapCell, HeatmapProjection, LiquidityEventPrimitive, LiveMarks, PriceWindow,
    SettledProjection, TapeFacts, UnbuiltMarks, normalized_area_size, normalized_log_intensity,
};
pub use past_heat::{PastHeat, PlacedPastHeat, project_past_heat};
pub use past_tape::{PastBars, PastTape, past_block_ms, past_span, project_past_tape};
pub use pending::PendingTape;
pub use price_shift::PriceShift;
pub use reduction_band::{EventBand, marker_band};
pub use tape::{TapeDotGeometry, merge_tape_dots, position_tape_at};
pub use tape_display::TapeBubbleDisplay;
pub use tape_frame::{
    TapeFrameInputs, TapeRebuild, project_past_tape_frame, project_retained_tape_frame,
    project_tape_frame, project_tape_frame_with_overlay, tape_frame_work,
};
pub use tape_geometry::{
    LEAD_READ_MARGIN, MAX_LEAD_SHARE, TapeHorizontalGeometry, drawn_gaps, finite_unit_f64,
    stale_book_gap,
};
pub use tape_memory::{
    PastTapeMemory, TapeDotFrame, TapeDotMemory, TapeDotView, TapeSource, TapeWork,
};
pub use tape_rebuild::{RunnerStopped, TapeRebuildRunner, TapeRebuilds};
pub use tape_rebuild_thread::RebuildThread;
pub(crate) use tape_reuse::seal_from_ms;
#[cfg(test)]
pub(crate) use tape_reuse::{NativeInputs, reusable_through};
pub use tape_reuse::{TapeCarry, TapeReuse};
pub(crate) use tape_seal::{PendingInputs, SealInputs, into_lane_of, lane_relabel, seal_tape};
pub use tape_seal::{TapeLineage, TapeOverlay, TapeSeal, draws_bubble};

use dots::DotHorizon;
use fold::{FoldOrder, fold_to_budget, pane_budgets};
use model::event_cap_key;
use tiers::{
    SizeScale, TierClusters, TierCut, TierGrouping, cluster_tier, refine_tier, tier_primitives,
};

pub use crate::history::HeatScale;
#[cfg(test)]
use heat_cells::percentile_99;
use heat_cells::{DraftCell, HeatKey, PriceRows, book_gaps, finish_cells};

/// One level's resting liquidity inside one bar: every size it showed and
/// for how long.
///
/// The accumulator behind a bar slot's summary band, which reads at the
/// largest size that stood there (`standing_quantity`).
struct SlotHeat {
    generation: u64,
    /// Σ quantity × milliseconds it was displayed for, inside this bar, and
    /// Σ peak × milliseconds.
    weighted: (Decimal, Decimal),
    /// Each run's size, peak and the milliseconds of this bar it covered.
    stands: Vec<(Decimal, Decimal, i64)>,
    /// The bar's own duration.
    span_ms: i64,
    /// When the level last changed inside this bar: what dates its colour.
    since_ms: i64,
    y0: f64,
    y1: f64,
}

impl SlotHeat {
    /// The largest size the level held, or exceeded, for
    /// [`constants::SLOT_WALL_STANDING_MS`] of the bar (the whole bar when it is
    /// shorter): the wall the tape drew at its own size, not the bar's average. A level
    /// that never stood that long reads by presence, `weighted / span_ms`, so a brief
    /// touch stays faint. Returns the quantity and its peak.
    fn standing_quantity(mut self) -> (Decimal, Decimal) {
        let needed = constants::SLOT_WALL_STANDING_MS.min(self.span_ms);
        self.stands.sort_by_key(|stand| std::cmp::Reverse(stand.0));
        let mut stood = 0_i64;
        for (quantity, peak, overlap) in &self.stands {
            stood = stood.saturating_add(*overlap);
            if stood >= needed {
                return (*quantity, *peak);
            }
        }
        let span = Decimal::from(self.span_ms);
        (self.weighted.0 / span, self.weighted.1 / span)
    }
}

/// Project retained order flow into `[0,1] × [0,1]` chart primitives.
///
/// Capture buckets are swept into visual ranges only for this frame. Retained
/// base history remains untouched when grouping or zoom changes.
///
/// The whole frame in one call, which is how the tests read a projection.
///
/// The app itself never takes this path: it redraws the tape far faster than it
/// redraws the map, so it holds the two halves apart — [`project_settled`] and
/// [`project_live`] — and puts them together per frame with
/// [`SettledProjection::with_live`]. Composing them here, in one call, is what
/// keeps that split honest: every test that asserts on a whole frame is
/// asserting on both halves joined exactly as the app joins them.
#[cfg(test)]
#[must_use]
pub fn project(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
) -> HeatmapProjection {
    project_with_dots(history, timeline, prices, None)
}

/// [`project`], keyed as volume dots on `dots` when the configuration asks
/// for them.
#[cfg(test)]
#[must_use]
pub fn project_with_dots(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    dots: Option<&VolumeDots>,
) -> HeatmapProjection {
    let settled = project_settled(history, timeline, prices, dots);
    let live = project_live(history, timeline, prices, &settled, dots);
    let mut frame = settled.with_live(live, history.config());
    frame.bbo_lines = Arc::new(project_bbo_paths(history, timeline, prices));
    frame
}

/// Build the half of the frame that is finished.
///
/// Everything here is about time that has stopped moving (resting liquidity, its
/// reductions, bubbles of bars whose prints are all in); a caller may keep and redraw
/// it unchanged until the layout moves under it.
///
/// `dots` keys the bubbles as volume dots when the configuration turns them
/// on ([`HeatmapConfig::volume_dots`]); off, it is ignored.
#[must_use]
pub fn project_settled(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    dots: Option<&VolumeDots>,
) -> SettledProjection {
    project_settled_grouped(history, timeline, prices, prices.high - prices.low, dots)
}

/// [`project_settled`] over `prices` grouped as a `visible_span` of price
/// asks: a window padded past the visible axis keeps the rows the axis alone
/// would draw.
#[must_use]
pub fn project_settled_grouped(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    visible_span: Decimal,
    dots: Option<&VolumeDots>,
) -> SettledProjection {
    let config = history.config();
    let dots = dots.filter(|_| config.volume_dots.enabled);
    let effective_grouping =
        EffectiveGrouping::resolve(config.display_grouping, config.price_grouping, visible_span);
    if !config.any_layer_enabled() {
        return SettledProjection::empty(false, effective_grouping);
    }
    let Some((time_start, time_end)) = timeline.timestamp_range() else {
        return SettledProjection::empty(true, effective_grouping);
    };

    // The depth layer is projected only while the map is both recording and on
    // screen on *either* pane: these cells span the normalized x axis, tape included,
    // and the renderer clips them per pane (`layer_clip`). Gating on the candles'
    // switch would delete the tape's map too. Hidden runs keep accumulating.
    let depth_enabled = config.depth_visible_anywhere();
    let retained_start = history
        .retention_start_ms()
        .map_or(time_start, |start| start.max(time_start));
    let open_run_end_ms = history.latest_book_ms().unwrap_or(time_end);
    let coverage: Vec<_> = if depth_enabled {
        history.coverage_segments().cloned().collect()
    } else {
        Vec::new()
    };
    let grouped = if depth_enabled {
        sweep_grouped_runs(
            history.runs_intersecting(retained_start, time_end),
            coverage.iter(),
            effective_grouping,
            GroupingWindow {
                start_ms: retained_start,
                end_ms: time_end,
                open_run_end_ms,
                price_low: prices.low,
                price_high: prices.high,
            },
        )
    } else {
        GroupedLiquidity::default()
    };

    // Where the book is drawn, and in what form.
    //
    // A bar slot is timeless, so drawing sub-bar runs inside it invents a clock. With a
    // tape on screen the tape keeps the runs themselves, and each bar slot carries one
    // summary band per level: the largest size that stood there for a second while the
    // bar ran. Both panes read on the same scale. Without a tape the chart draws every
    // run where it happened.
    let lane_view = timeline.lane_start_ms().is_some();
    // Sized once: a summary's drafts are counted after its runs, and
    // without a tape each run is at most one draft.
    let mut drafts = Vec::with_capacity(if lane_view { 0 } else { grouped.runs.len() });
    // One entry per run, so the intensity reference measures the book itself
    // rather than how many views a level happens to be drawn in.
    let mut run_quantities = Vec::with_capacity(grouped.runs.len());
    let mut summary: BTreeMap<(usize, Decimal, RestingSide), SlotHeat> = BTreeMap::new();
    let mut rows = PriceRows::new(effective_grouping, prices);
    for run in &grouped.runs {
        let Some((y0, y1)) = rows.get(run.price_bucket) else {
            continue;
        };
        let draft = |x0: f64, x1: f64, quantity: Decimal| DraftCell {
            generation: run.generation,
            side: run.side,
            price_bucket: run.price_bucket,
            quantity,
            peak: run.peak,
            x0,
            x1,
            y0,
            y1,
            at_ms: run.since_ms,
            carried: false,
            time_averaged: false,
            current_book: false,
            lead_span: None,
        };

        let mut drawn = false;
        if lane_view {
            for span in timeline.slots_between(run.start_ms, run.end_ms) {
                let overlap = run
                    .end_ms
                    .min(span.end_ms)
                    .saturating_sub(run.start_ms.max(span.start_ms));
                if overlap <= 0 {
                    continue;
                }
                let entry = summary
                    .entry((span.index, run.price_bucket, run.side))
                    .or_insert(SlotHeat {
                        generation: run.generation,
                        weighted: (Decimal::ZERO, Decimal::ZERO),
                        stands: Vec::new(),
                        span_ms: (span.end_ms - span.start_ms).max(1),
                        since_ms: run.since_ms,
                        y0,
                        y1,
                    });
                let overlap_ms = Decimal::from(overlap);
                entry.weighted = (
                    entry
                        .weighted
                        .0
                        .saturating_add(run.quantity.saturating_mul(overlap_ms)),
                    entry
                        .weighted
                        .1
                        .saturating_add(run.peak.saturating_mul(overlap_ms)),
                );
                entry.stands.push((run.quantity, run.peak, overlap));
                entry.generation = entry.generation.max(run.generation);
                entry.since_ms = entry.since_ms.max(run.since_ms);
                drawn = true;
            }
            // The run's bands on the tape are the live half's: they are read
            // on every frame's own clock (`lane_heat`), never from a cut this
            // half may hold for a whole projection interval. The run still
            // counts toward the scale both panes are coloured on.
            if let (Some(x0), Some(x1)) = (
                timeline.locate_in_lane_clamped(run.start_ms),
                timeline.locate_in_lane_clamped(run.end_ms),
            ) && x1.normalized > x0.normalized
            {
                drawn = true;
            }
        } else if let (Some(x0), Some(x1)) = (
            timeline.locate_clamped(run.start_ms),
            timeline.locate_clamped(run.end_ms),
        ) && x1.normalized > x0.normalized
        {
            drafts.push(draft(x0.normalized, x1.normalized, run.quantity));
            drawn = true;
        }
        if drawn {
            run_quantities.push(run.quantity);
        }
    }
    drafts.reserve(summary.len());
    for ((index, price_bucket, side), heat) in summary {
        let (x0, x1) = timeline.slot_bounds(index);
        let (generation, y0, y1, at_ms) = (heat.generation, heat.y0, heat.y1, heat.since_ms);
        let (quantity, peak) = heat.standing_quantity();
        drafts.push(DraftCell {
            generation,
            side,
            price_bucket,
            quantity,
            peak,
            x0,
            x1,
            y0,
            y1,
            at_ms,
            carried: false,
            time_averaged: false,
            current_book: false,
            lead_span: None,
        });
    }

    let liquidity_reference = heat_cells::liquidity_reference(config, run_quantities.into_iter());

    // Hidden heat is gated after the reference, so the depletion floors keyed to the
    // P99 never move with the map switch, and before the drop accounting, so the health
    // counters never blame the cap for hidden cells. The cap keeps the strongest walls.
    // Colour reads the scale the book had when a band began, never the drawn
    // slice nor a later book: zoom, pan and time cannot recolour a level.
    let heat_scale = depth_enabled
        .then(|| history.heat_scale_at(open_run_end_ms))
        .flatten();
    let key = HeatKey {
        reference: liquidity_reference,
        scales: heat_scale.map(|_| history),
        row_levels: heat_cells::row_levels(config, effective_grouping),
    };
    let (cells, dropped_cells) = finish_cells(drafts, key, config);

    // A print is on the tape while inside the rolling window, and belongs to its bar's
    // slot once it ages out or, while summarizing, immediately: a summary must be
    // complete at every instant. Raw prints are drawn exactly once; only the aggregate
    // may overlap the tape it was computed from. Summarizing is the trader's switch
    // alone: `RenderContext::bubbles` refuses a two-sided mark while a side is hidden.
    // Volume dots replace the summary: a dot already holds both sides.
    let summarizing = config.bubble_candle_summary && dots.is_none();

    // The chart is cut in two at the oldest bar still taking orders. What
    // follows that instant is redrawn from the tape every frame, so this half
    // deliberately stops short of it; what precedes it is finished and is what
    // this build is for.
    let live_from_ms = timeline.live_boundary_ms();
    let mut settled = cluster_tier(
        history,
        timeline,
        prices,
        &coverage,
        TierGrouping {
            slots: effective_grouping,
            lane: lane_grouping(config),
        },
        TierCut {
            range: (None, live_from_ms),
            tape_from_ms: None,
            reach_ms: None,
            dots,
            match_before_tape: false,
        },
        summarizing,
    );
    // The size scale is a statement about the session, never the screen: the same
    // print keeps the same area through every zoom, and an over-scale merge saturates
    // at full size. Accumulated per print (`SessionScale`), so it costs the same for
    // any retention, and it ignores the display filter below. Volume dots read their
    // own full quantity; the painter sizes each pane on its biggest dot ([`DotSizing`]).
    let aggression_reference = if dots.is_some() {
        dot_full_quantity(config)
    } else {
        history.bubble_size_reference()
    };

    // A reduction is allocated by the half that owns the prints around it, so
    // the same removed quantity is never claimed as evidence twice. Cut at the
    // same instant the prints were.
    let mut events = if config.liquidity_events_enabled() {
        liquidity_events(&grouped.transitions)
    } else {
        Vec::new()
    };
    let live_events = match live_from_ms {
        Some(from) => {
            let mut live = Vec::new();
            let mut kept = Vec::with_capacity(events.len());
            for event in std::mem::take(&mut events) {
                if event.timestamp_ms >= from {
                    live.push(event);
                } else {
                    kept.push(event);
                }
            }
            events = kept;
            live
        }
        None => Vec::new(),
    };
    correlate_tier(&mut events, &mut settled, config, summarizing);
    let dropped_liquidity_events = filter_events(&mut events, history, liquidity_reference);

    let (prints_scale, slots_scale) = SizeScale::of(history, dots.is_some());
    let (settled_marks, floored_quantity) = refine_tier(
        settled,
        config,
        prints_scale,
        timeline,
        effective_grouping,
        summarizing,
        dots.map(|dots| (dots, DotHorizon::of(history))),
    );
    // A pie carries a whole bar and a tape mark one print, so pies get their own scale,
    // as session-anchored as the print scale: the busiest minute a price level saw
    // (`SummaryScale`), never the pies on screen. Under a fixed reference both return
    // the pinned quantity, so nothing on screen may rescale a mark.
    let summary_reference = if summarizing {
        history.bubble_summary_reference()
    } else {
        aggression_reference
    };

    let mut aggressions = tier_primitives(
        settled_marks,
        timeline,
        prices,
        (prints_scale, slots_scale),
        dots,
    );
    let (chart_budget, _) = pane_budgets(config.max_aggression_primitives, &config.live_lane);
    let before_fold = aggressions.len();
    // Dots are never folded to the budget (which dots a fold joins shifts as prints
    // arrive and the chart pans); the window ladder already bounds their count.
    if dots.is_none() {
        fold_to_budget(
            &mut aggressions,
            chart_budget,
            FoldOrder::SmallestFirst,
            // The scale the marks were drawn on: summary pies folded against the print
            // scale would all peg at the largest radius.
            slots_scale,
            Some(timeline),
        );
    }
    let folded_aggressions = before_fold.saturating_sub(aggressions.len());

    let liquidity_events = event_primitives(events, timeline, prices, effective_grouping);

    // Coverage primitives describe the depth layer, so a bubbles-only frame emits no
    // gap marks. The gap switch also covers the leading span before capture: it is one
    // legend entry.
    // Paint order once here, so each frame merges rather than sorts this half.
    model::order_marks(&mut aggressions, dots.is_some());
    let gaps = if depth_enabled && config.show_gaps {
        book_gaps(history, time_start, time_end, |time_ms| {
            timeline.locate_clamped(time_ms).map(|x| x.normalized)
        })
    } else {
        Vec::new()
    };

    SettledProjection {
        enabled: true,
        summarized: summarizing,
        volume_dots: dots.is_some(),
        floored_quantity,
        cells: Arc::new(cells),
        aggressions,
        liquidity_events: Arc::new(liquidity_events),
        gaps: Arc::new(gaps),
        effective_grouping,
        liquidity_reference,
        heat_scale,
        aggression_reference,
        summary_reference,
        dropped_cells,
        folded_aggressions,
        dropped_liquidity_events,
        live_from_ms,
        live_events,
        live_events_through_ms: (depth_enabled && config.liquidity_events_enabled())
            .then(|| open_run_end_ms.min(time_end.saturating_sub(1))),
    }
}

/// Build the marks of the part of the chart that is still moving: the prints
/// rolling through the lane, and the bar still taking orders.
///
/// Cheap by construction — it only ever touches the prints after
/// [`SettledProjection::live_from_ms`] — so a caller may run it on every frame
/// and have a print reach the screen in the frame after it arrived.
///
/// `settled` supplies the two size scales, so a print large enough to move them
/// resizes the chart when that half is next rebuilt, not the instant it lands.
///
/// `dots` keys volume dots exactly when `settled` was keyed as dots, so the
/// two halves never disagree about what a bubble is.
#[must_use]
pub fn project_live(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    settled: &SettledProjection,
    dots: Option<&VolumeDots>,
) -> LiveMarks {
    project_live_after(history, timeline, prices, settled, dots, None)
}

/// [`project_live`], continuing the native tape of the publication in
/// `reuse` where that is exact: its cells before its seal are copied and only
/// the prints after the seal are folded, so a wide tape window costs a pass
/// what a narrow one does. The marks are the ones [`project_live`] builds.
#[must_use]
pub fn project_live_after(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    settled: &SettledProjection,
    dots: Option<&VolumeDots>,
    reuse: Option<TapeReuse<'_>>,
) -> LiveMarks {
    let mut fold = LaneFold::default();
    project_live_folded(
        history, timeline, prices, settled, dots, reuse, &mut fold, false,
    )
}

/// [`project_live_after`] on the lane `fold` its worker keeps between
/// requests, so an averaged lane folds only the runs closed since the last.
/// With `leave_tape_marks`, a native tape's marks are not built: the painter
/// places its dots from the cells ([`LiveMarks::tape_facts`]), which the
/// frame seals, and only their count and price span are kept
/// ([`LiveMarks::unbuilt`]).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn project_live_folded(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    settled: &SettledProjection,
    dots: Option<&VolumeDots>,
    reuse: Option<TapeReuse<'_>>,
    fold: &mut LaneFold,
    leave_tape_marks: bool,
) -> LiveMarks {
    let config = history.config();
    if !settled.enabled || !config.any_layer_enabled() {
        return LiveMarks::default();
    }
    let live_now_x = timeline
        .live_now_position()
        .map(|position| position.normalized);
    let (cells, dropped_cells, current_book) = lane_heat::project_lane_heat_scaled(
        history,
        timeline,
        prices,
        settled.effective_grouping,
        (settled.liquidity_reference, settled.heat_scale.is_some()),
        fold,
    );
    let gaps = lane_heat::lead_gaps(history, timeline);
    // No boundary means no bar is represented at all, so there is no live half
    // to draw — and no reason to walk the retained tape looking for one.
    // Hidden bubbles are not a reason to skip: prints still label reductions as
    // aggression-aligned, so they are clustered and matched, and only marks drop later.
    let Some(live_from_ms) = settled.live_from_ms else {
        return LiveMarks {
            live_now_x,
            cells,
            gaps,
            dropped_cells,
            current_book,
            ..LiveMarks::default()
        };
    };
    // Literally the same rule as the settled half; the renderer handles a one-sided
    // frame (`RenderContext::bubbles`).
    let dots = dots.filter(|_| settled.volume_dots);
    let summarizing = config.bubble_candle_summary && dots.is_none();
    // Same rule as the settled half: this is the *tape's* projection, so a
    // switch on the candles may not empty it.
    let coverage: Vec<_> = if config.depth_visible_anywhere() {
        history.coverage_segments().cloned().collect()
    } else {
        Vec::new()
    };
    let lane_from_ms = timeline.lane_start_ms();
    let native =
        dots.filter(|dots| dots.native_tape)
            .zip(lane_from_ms)
            .map(|(dots, lane_from_ms)| tape_reuse::NativeInputs {
                history,
                timeline,
                prices,
                settled,
                dots,
                coverage: &coverage,
                live_from_ms,
                lane_from_ms,
            });
    let continuation = reuse
        .zip(native.as_ref())
        .and_then(|(reuse, native)| tape_reuse::reusable_through(reuse, native));
    let through_ms = continuation.map(|continuation| continuation.through_ms);
    let mut tier = cluster_tier(
        history,
        timeline,
        prices,
        &coverage,
        TierGrouping {
            slots: settled.effective_grouping,
            lane: lane_grouping(config),
        },
        TierCut {
            range: (
                Some(through_ms.map_or(live_from_ms, |through| through.max(live_from_ms))),
                None,
            ),
            tape_from_ms: lane_from_ms,
            reach_ms: None,
            dots,
            match_before_tape: native.is_some(),
        },
        summarizing,
    );
    let (mut events, carry) = match &native {
        Some(native) => tape_reuse::match_native(&mut tier, native, continuation),
        None => {
            let mut events = tape_reuse::live_reductions(
                history,
                timeline,
                prices,
                settled,
                &coverage,
                live_from_ms,
            );
            correlate_tier(&mut events, &mut tier, config, summarizing);
            (events, None)
        }
    };
    let dropped_liquidity_events = filter_events(&mut events, history, settled.liquidity_reference);
    let (prints_scale, slots_scale) = SizeScale::of(history, dots.is_some());
    let (mut marks, mut floored_quantity) = refine_tier(
        tier,
        config,
        prints_scale,
        timeline,
        settled.effective_grouping,
        summarizing,
        dots.map(|dots| (dots, DotHorizon::of(history))),
    );
    if let (Some(reuse), Some(through_ms), Some(dots)) = (reuse, through_ms, dots) {
        floored_quantity += tape_reuse::continue_tape(
            &mut marks,
            reuse.previous,
            through_ms,
            lane_from_ms,
            history.evicted_through_ms(),
            dots.tape_window_ms,
            config,
        );
    }
    let tape_facts = marks.tape_facts.take().map(|clusters| {
        let floor = config.bubbles.min_quantity_decimal().unwrap_or_default();
        let floored_quantity = clusters
            .iter()
            .filter(|cluster| cluster.quantity < floor)
            .map(|cluster| cluster.quantity)
            .sum();
        Arc::new(TapeFacts {
            clusters,
            evicted_through_ms: history.evicted_through_ms(),
            floored_quantity,
            opening_bursts: history.opening_bursts().to_vec(),
            floor,
            seal: None,
            carry: carry.map(Arc::new),
        })
    });
    // This half carries marks for *both* panes (tape prints and, with the summary on,
    // the forming bar's slot marks), folded apart: the renderer clips, sizes and gates
    // per pane, so a merged mark would be wrong in both.
    // Dots carry the typed scale the settled half carries; the painter sizes
    // each pane on screen.
    let unbuilt = native.as_ref().filter(|_| leave_tape_marks).map(|native| {
        tiers::native_tape_summary(
            &std::mem::take(&mut marks.tape),
            timeline,
            prices,
            native.dots,
        )
    });
    let (mut tape_marks, mut slot_marks): (Vec<_>, Vec<_>) =
        tier_primitives(marks, timeline, prices, (prints_scale, slots_scale), dots)
            .into_iter()
            .partition(|mark| mark.live);
    let before = tape_marks.len() + slot_marks.len();
    let (chart_budget, lane_budget) =
        pane_budgets(config.max_aggression_primitives, &config.live_lane);
    // Dots never fold to the budget; see `project_settled`.
    if dots.is_none() {
        fold_to_budget(
            &mut tape_marks,
            lane_budget,
            FoldOrder::OldestFirst,
            prints_scale,
            None,
        );
    }
    // The forming bar's marks are candle marks and answer to the candles'
    // budget and the candles' ranking. Sized on the summary scale when there is
    // one: folding a pie against the print scale would peg it at the largest radius.
    if dots.is_none() {
        fold_to_budget(
            &mut slot_marks,
            chart_budget,
            FoldOrder::SmallestFirst,
            slots_scale,
            Some(timeline),
        );
    }
    tape_marks.append(&mut slot_marks);
    let folded_aggressions = before.saturating_sub(tape_marks.len());

    LiveMarks {
        aggressions: tape_marks,
        tape_facts,
        liquidity_events: event_primitives(events, timeline, prices, settled.effective_grouping),
        dropped_liquidity_events,
        folded_aggressions,
        floored_quantity,
        live_now_x,
        cells,
        gaps,
        dropped_cells,
        current_book,
        unbuilt,
    }
}

/// The quantity a full-size volume dot holds: the dots' own
/// [`VolumeDotStyle::full_quantity`](crate::config::VolumeDotStyle::full_quantity),
/// never the prints' `size_reference_quantity`.
#[must_use]
pub fn dot_full_quantity(config: &HeatmapConfig) -> Decimal {
    Decimal::from_f64(config.volume_dots.full_quantity)
        .or_else(|| Decimal::from_f64(crate::config::DEFAULT_VOLUME_DOT_FULL_QUANTITY))
        .unwrap_or_default()
}

/// Allocate `events` to the prints of one half of the chart.
///
/// Each half is handed only the reductions timestamped inside it, so a removed
/// quantity is claimed as evidence exactly once however the chart is cut.
fn correlate_tier(
    events: &mut [LiquidityEvent],
    tier: &mut TierClusters,
    config: &HeatmapConfig,
    summarizing: bool,
) {
    if summarizing {
        // The views overlap, so they are correlated apart: neither may allocate
        // the same reduction twice within itself, and a print drawn in both
        // places carries the same fact in both. The markers themselves keep the
        // slot pass's numbers, which cover every print of every bar.
        correlate_liquidity(
            &mut events.to_vec(),
            &mut tier.tape,
            config.liquidity_correlation_ms,
        );
        correlate_liquidity(events, &mut tier.slot, config.liquidity_correlation_ms);
    } else {
        // Disjoint: one pass over both, so a reduction is allocated across the
        // whole visible tape exactly as it always was. `correlate_liquidity`
        // mutates in place without reordering, so the halves split back apart.
        let tape_len = tier.tape.len();
        let mut both = std::mem::take(&mut tier.tape);
        both.append(&mut tier.slot);
        correlate_liquidity(events, &mut both, config.liquidity_correlation_ms);
        tier.slot = both.split_off(tape_len);
        tier.tape = both;
    }
}

/// Drop the reductions not worth a marker, and report how many the safety cap
/// took with them.
fn filter_events(
    events: &mut Vec<LiquidityEvent>,
    history: &LiquidityHistory,
    liquidity_reference: Decimal,
) -> usize {
    let config = history.config();
    // Display floors: an unattributed pull must be deep (fraction of its level, or a
    // full pull) AND big (share of the book's reference) to draw. Aligned reductions
    // are exempt, and the cap below keeps them ahead of unattributed ones, so a
    // bubble can only point at a hidden event in the extreme case where aligned
    // events alone exceed the cap (reported via dropped counters).
    //
    // The size floor reads the scale the book had when the pull happened
    // ([`LiquidityHistory::heat_scale_at`]), never the visible slice's P99: keyed to
    // the screen, a pan or a zoom moved the floor and the same pull blinked in and
    // out. The visible reference stands in only before any book was measured.
    let share = Decimal::from_f32(config.min_unattributed_pull_share).unwrap_or(Decimal::ZERO);
    let pull_floor = |timestamp_ms: i64| {
        let reference = match config.intensity_mode {
            IntensityMode::Fixed(_) => liquidity_reference,
            IntensityMode::VisibleP99 => history
                .heat_scale_at(timestamp_ms)
                .and_then(|scale| scale.top_size())
                .unwrap_or(liquidity_reference),
        };
        reference * share
    };
    events.retain(|event| {
        if matches!(event.evidence, LiquidityEvidence::AggressionAligned) {
            return true;
        }
        (event.full_removal || event.fraction >= config.min_unattributed_reduction)
            && event.removed >= pull_floor(event.timestamp_ms)
    });

    // Per-layer display switches, applied after correlation so bubbles keep
    // their matched evidence (and their consumption marks) even when the
    // depletion markers themselves are hidden.
    events.retain(|event| match event.evidence {
        LiquidityEvidence::AggressionAligned => config.show_aligned_depletion,
        LiquidityEvidence::DepthOnly => config.show_unattributed_reductions,
    });

    let dropped = events.len().saturating_sub(config.max_visible_cells);
    if dropped > 0 {
        events.sort_by_key(|event| {
            event_cap_key(
                event.evidence,
                event.removed,
                event.timestamp_ms,
                event.event_id,
            )
        });
        events.truncate(config.max_visible_cells);
    }
    dropped
}

/// Place reductions on the chart.
fn event_primitives(
    events: Vec<LiquidityEvent>,
    timeline: &BarTimeline,
    prices: PriceWindow,
    grouping: EffectiveGrouping,
) -> Vec<LiquidityEventPrimitive> {
    events
        .into_iter()
        .filter_map(|event| {
            let x = timeline.locate(event.timestamp_ms)?.normalized;
            let clipped_low = event.price_bucket.max(prices.low);
            let clipped_high = (event.price_bucket + grouping.bucket_width).min(prices.high);
            let y0 = prices.y(clipped_high)?;
            let y1 = prices.y(clipped_low)?;
            (y1 > y0).then_some(LiquidityEventPrimitive {
                event_id: event.event_id,
                generation: event.generation,
                side: event.side,
                price_bucket: event.price_bucket,
                timestamp_ms: event.timestamp_ms,
                before: event.before,
                after: event.after,
                removed: event.removed,
                fraction: event.fraction,
                full_removal: event.full_removal,
                matched_quantity: event.matched_quantity,
                matched_fraction: event.matched_fraction,
                evidence: event.evidence,
                x,
                y0,
                y1,
            })
        })
        .collect()
}

/// The price resolution the tape clusters on.
///
/// Native, always: adaptive grouping compresses the candles, and resolving it
/// against the visible span would let the candles' zoom decide which tape prints
/// fuse. The tape has room for prints one by one, so it clusters at capture
/// resolution and stays the same through every zoom of the pane beside it.
fn lane_grouping(config: &HeatmapConfig) -> EffectiveGrouping {
    // Only the adaptive mode is overridden. `Multiple(n)` is the trader asking for rows
    // that wide and has nothing to do with zoom, so the tape obeys it like the candles.
    let display = match config.display_grouping {
        DisplayGrouping::Adaptive { .. } => DisplayGrouping::Native,
        chosen => chosen,
    };
    EffectiveGrouping::resolve(display, config.price_grouping, Decimal::ZERO)
}

#[cfg(test)]
mod tests;
