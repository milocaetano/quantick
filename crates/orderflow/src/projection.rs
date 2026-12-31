//! Renderer-independent projection of RLE history into normalized primitives.

use std::sync::Arc;

use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive as _;

use super::LiquidityHistory;
use super::cache_epoch::CacheEpoch;
use super::config::{DisplayGrouping, HeatmapConfig, IntensityMode};
use super::grouping::EffectiveGrouping;
pub use super::interaction::LiquidityEvidence;
use super::interaction::{LiquidityEvent, correlate_liquidity};
use super::rebuild_cause::{TapeFold, TapeRefold};
use super::timeline::BarTimeline;

mod bbo_lines;
mod candle_dots;
mod constants;
mod depth_display;
pub use depth_display::{
    BOOK_AGE_CAPTION_MS, GapMarks, book_age_caption, current_book_preview, depth_caption,
    depth_cell_slots, gap_label, gap_marks_bounds,
};
mod dots;
pub mod flow_tape;
mod fold;
mod heat_blocks;
mod heat_cells;
mod heat_tiles;
mod lane_heat;
mod market_transform;
mod model;
mod reduction_band;
mod tape;
use tape::aggregate::{native_cells, tape_group, tape_memory, tiers};
use tape::held::{carried, past_book, past_heat, past_tape};
use tape::live::{pending, pending_overlay, tape_display, tape_frame, tape_geometry};
use tape::seal::{bubble_chunks, tape_rebuild, tape_rebuild_thread, tape_reuse, tape_seal};

pub use bbo_lines::{
    BboLine, BboPath, BboStroke, StepPoint, bbo_hidden_caption, bbo_lines, bbo_outward_offset_px,
    bbo_strokes, bbo_zoom_needed, decimate_columns, past_bbo_lines, project_bbo_paths,
};
pub(crate) use bubble_chunks::{BubbleChunks, FoldPass};
pub use bubble_chunks::{bubble_chunk_ms, past_block_ms};
pub use candle_dots::{
    CandleDot, CandleDotFrame, CandleDotGrid, CandleDotView, CandleFootprint,
    CandleFootprintSource, CandleGroupMemory, project_candle_dots,
};
pub use carried::{CarriedTape, HeldAsk, MovingTape, TAPE_STILL_FRAMES, TapeMotionKey};
pub(crate) use constants::HELD_FOLD_PIECES_PER_PASS;
pub use constants::{
    CANDLE_GROUP_HOLD_BAND, CANDLE_GROUP_MIN_WIDTH_PX, CANDLE_MARK_MAX_RADIUS_PX,
    DOT_LEVEL_LADDER_TICKS, DOT_WINDOW_CELL_PX, DOT_WINDOW_LADDER_MS, FRAME_WORK_BUDGET,
    MIN_DOT_RADIUS_PX,
};
pub use dots::{
    DotRungMemory, DotScale, DotSizing, DotZoom, PaneGeometry, VolumeDots, candle_dot_px,
    dot_level_ticks, dot_radius_range, dot_window_ms, hold_rung, lane_bars, tape_price_range,
};
use heat_blocks::ReadyBars;
#[cfg(test)]
pub(crate) use heat_blocks::bar_dots::tests::matched_at_once;
use heat_blocks::bar_dots::{DotPass, DrawnBar};
pub(crate) use heat_blocks::{BookRead, PIECE_RUNS};
pub use heat_blocks::{HeatBlockStats, HeatBlocks};
pub use heat_tiles::HeatTile;
pub(crate) use lane_heat::carry_state;
pub use lane_heat::{BookCarry, CARRIED_BOOK_ALPHA, LaneFold, book_carry};
pub use market_transform::MarketTransform;
pub use model::{
    AggressionPrimitive, BEFORE_CAPTURE, BOOK_BEYOND_LEAD, BOOK_NOT_CURRENT, BOOK_PENDING,
    BookSource, CellHitContext, FlowCellHit, FrameEvents, GapPrimitive, HISTORY_EVICTED,
    HandedReductions, HeatmapCell, HeatmapProjection, LiquidityEventPrimitive, LiveMarks,
    PriceWindow, SettledProjection, TapeFacts, UnbuiltMarks, normalized_area_size,
};
pub use native_cells::{CellRun, NativeCells};
pub(crate) use past_book::read_book;
#[cfg(test)]
pub(crate) use past_heat::project_past_heat;
pub use past_heat::{FadingHeat, HELD_CROSSFADE_FRAMES, HeldHeat, PastHeat, PlacedPastHeat};
pub use past_tape::{PastBars, PastTape, past_span};
pub(crate) use past_tape::{read_past_tape, tape_coverage};
pub use pending::PendingTape;
pub use reduction_band::{EventBand, marker_band};
pub use tape::{TapeDotGeometry, held_marks_at, merge_tape_dots, position_tape_at};
pub use tape_display::TapeBubbleDisplay;
pub use tape_frame::{
    TapeFrameInputs, TapeRebuild, project_past_tape_frame, project_retained_tape_frame,
    project_tape_frame_with_overlay, tape_frame_work,
};
pub use tape_geometry::{
    LEAD_READ_MARGIN, MAX_LEAD_SHARE, TapeHorizontalGeometry, finite_unit_f64,
};
#[cfg(test)]
pub(crate) use tape_memory::KEPT_LEVELS;
pub use tape_memory::{TapeDotFrame, TapeDotMemory, TapeDotView, TapeSource, TapeWork};
pub use tape_rebuild::{RunnerStopped, TapeRebuildRunner, TapeRebuilds};
pub use tape_rebuild_thread::RebuildThread;
pub use tape_reuse::TapeCarry;
pub(crate) use tape_reuse::seal_from_ms;
#[cfg(test)]
pub(crate) use tape_reuse::{NativeInputs, reusable_through};
pub(crate) use tape_seal::{PendingInputs, SealInputs, into_lane_of, lane_relabel, seal_tape};
pub use tape_seal::{TapeKey, TapeLineage, TapeOverlay, TapeSeal, draws_bubble};

use dots::DotHorizon;
use fold::{FoldOrder, fold_to_budget, pane_budgets};
use model::event_cap_key;
use tiers::{
    SizeScale, TierClusters, TierCut, TierGrouping, cluster_tier, refine_tier, tier_primitives,
};

pub use crate::history::HeatScale;
use heat_blocks::{CoarseRows, Handed, HeatAsk, MarkAsk, SettledHeat, SettledMarks};
use heat_cells::{HeatKey, PriceRows, book_gaps, finish_capped};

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
    project_settled_grouped(
        history,
        timeline,
        prices,
        prices.high - prices.low,
        dots,
        &mut HeatBlocks::default(),
    )
}

/// [`project_settled`] over `prices` grouped as a `visible_span` of price
/// asks: a window padded past the visible axis keeps the rows the axis alone
/// would draw. Sealed bars' heat, bubbles and reductions are
/// read from `blocks`, and what this build settles is kept there
/// ([`HeatBlocks`]).
#[must_use]
pub fn project_settled_grouped(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    visible_span: Decimal,
    dots: Option<&VolumeDots>,
    blocks: &mut HeatBlocks,
) -> SettledProjection {
    let asked = (prices, visible_span);
    project_settled_piece(history, timeline, asked, dots, blocks, BookRead::Whole).unwrap_or_else(
        |_| {
            let (display, base) = (
                history.config().display_grouping,
                history.config().price_grouping,
            );
            let grouping = EffectiveGrouping::resolve(display, base, visible_span);
            SettledProjection::empty(true, grouping)
        },
    )
}

/// [`project_settled_grouped`], reading as much of the book as `read` says.
///
/// # Errors
///
/// The bars that can be drawn, when more is still to be read: one piece of it
/// was, and the caller asks again.
pub(crate) fn project_settled_piece(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    (prices, visible_span): (PriceWindow, Decimal),
    dots: Option<&VolumeDots>,
    blocks: &mut HeatBlocks,
    read: BookRead,
) -> Result<SettledProjection, ReadyBars> {
    let config = history.config();
    let dots = dots.filter(|_| config.volume_dots.enabled);
    let effective_grouping =
        EffectiveGrouping::resolve(config.display_grouping, config.price_grouping, visible_span);
    if !config.any_layer_enabled() {
        return Ok(SettledProjection::empty(false, effective_grouping));
    }
    let Some((time_start, time_end)) = timeline.timestamp_range() else {
        return Ok(SettledProjection::empty(true, effective_grouping));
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
    // Colour reads the scale the book had when a band began, never the drawn
    // slice nor a later book: zoom, pan and time cannot recolour a level.
    let key = HeatKey {
        scales: history,
        row_levels: heat_cells::row_levels(config, effective_grouping),
    };
    // Without a tape each sealed bar keeps its share of the window's cap, over the most
    // slots a window of this zoom spans rounded up to a power of two: the
    // window never draws more, and a drag, whatever window it asks for, or
    // a bar closing at the edge, keeps each bar's bands ([`HeatTile`]); only
    // a zoom across a power of two recaps them.
    let tile_cap = config.max_visible_cells / timeline.cap_slots().max(1).next_power_of_two();
    // With the tape closed each bar keeps its dots, and its reductions with them.
    let reductions = depth_enabled && config.liquidity_events_enabled();
    let layers = config.aggressions_visible_anywhere() || reductions;
    let bar_dots =
        dots.filter(|dots| layers && !dots.native_tape && timeline.lane_start_ms().is_none());
    let heat_ask = HeatAsk {
        history,
        timeline,
        prices,
        grouping: effective_grouping,
        coverage: &coverage,
        events: reductions,
        unmatched_only: dots.is_some_and(|dots| dots.native_tape),
        dots: bar_dots,
        start_ms: retained_start,
        end_ms: time_end,
        open_run_end_ms,
        key,
        tile_cap,
        coarse: CoarseRows::of(
            prices,
            effective_grouping,
            visible_span,
            timeline.cap_slots(),
        ),
        epoch: CacheEpoch::of(history, &heat_blocks::settled_settings(config)),
        read,
    };
    let heat = if depth_enabled {
        blocks.assemble(&heat_ask)?
    } else {
        SettledHeat::default()
    };

    let held_from_ms = heat.held_from_ms;

    // Hidden heat is gated before the drop accounting, so the health counters
    // never blame the cap for hidden cells. The cap keeps the strongest walls.
    let heat_scale = depth_enabled
        .then(|| history.heat_scale_at(open_run_end_ms))
        .flatten();
    let untiled_cap = if timeline.lane_start_ms().is_some() {
        // Bounded by the rows ([`heat_blocks::CoarseRows`]), as its tile is.
        usize::MAX
    } else {
        config
            .max_visible_cells
            .saturating_sub(tile_cap.saturating_mul(heat.tiles.len()))
    };
    let (cells, dropped_cells) = finish_capped(heat.drafts, key, config, untiled_cap);
    let dropped_cells = dropped_cells + heat.tile_dropped;
    let tiles = Arc::new(heat.tiles);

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
    // same instant the prints were; with no bar on screen there is no half to
    // draw either in.
    let mut events = if reductions { heat.events } else { Vec::new() };
    let handed_through_ms = match bar_dots {
        Some(_) => open_run_end_ms.saturating_sub(1),
        None => open_run_end_ms.min(time_end.saturating_sub(1)),
    };
    // In time order (`HeatBlocks::assemble`), so one cut ends them. The live
    // half's come from the log, which sweeps only the book that arrived
    // since the last build.
    let (done, open_dots): (Vec<_>, Vec<_>) = match bar_dots {
        Some(_) => blocks.bar_dots(&heat_ask),
        None => Vec::new(),
    }
    .into_iter()
    .partition(|bar| bar.done.is_some());
    let mut handed = match live_from_ms {
        Some(_) if reductions && bar_dots.is_some() => {
            // What the open bars have not matched yet.
            match open_dots.iter().map(|bar| bar.through_ms).min() {
                Some(from) if read != BookRead::SoFar => {
                    blocks.hand_reductions(&heat_ask, from.saturating_sub(1), handed_through_ms)
                }
                _ => Handed::default(),
            }
        }
        Some(from) if reductions => {
            let live = events.split_off(events.partition_point(|event| event.timestamp_ms < from));
            if read == BookRead::SoFar {
                // Its reductions come with the rest of the bar.
                Handed::default()
            } else if heat.holds_last_bar {
                Handed::holding(&heat_ask, live)
            } else {
                let after_ms = from.max(retained_start).saturating_sub(1);
                blocks.hand_reductions(&heat_ask, after_ms, handed_through_ms)
            }
        }
        _ => Handed::default(),
    };
    // No print of the live half matches one either without a tape.
    if heat_ask.unmatched_only && timeline.lane_start_ms().is_none() {
        handed.all = handed.unmatched.clone();
    }
    // Bubbles and reductions read the history before the window too, so its
    // left edge settles as its middle does ([`HeatBlocks::assemble_marks`]).
    // With no bubble and no reduction drawn, no print is settled.
    // Dots are never folded to the budget (which dots a fold joins shifts as prints
    // arrive and the chart pans); the window ladder already bounds their count.
    let (chart_budget, _) = pane_budgets(config.max_aggression_primitives, &config.live_lane);
    let marks = live_from_ms
        .filter(|_| bar_dots.is_none())
        .filter(|_| reductions || config.aggressions_visible_anywhere())
        .map_or_else(SettledMarks::default, move |live_from_ms| {
            blocks.assemble_marks(
                &heat_ask,
                &MarkAsk {
                    slots: effective_grouping,
                    dots,
                    summarizing,
                    live_from_ms,
                    reductions,
                    budget: dots.is_none().then_some(chart_budget),
                },
                events,
            )
        });
    let mut floored_quantity = marks.floored;
    let mut liquidity_events = marks.events;
    let mut dropped_liquidity_events =
        cap_reductions(&mut liquidity_events, config.max_visible_cells, |event| {
            (
                event.evidence,
                event.removed,
                event.timestamp_ms,
                event.event_id,
            )
        });
    if !marks.off_rows.is_empty() {
        let off_rows: std::collections::BTreeSet<u64> = marks.off_rows.into_iter().collect();
        liquidity_events.retain(|event| !off_rows.contains(&event.event_id));
    }

    // A pie carries a whole bar and a tape mark one print, so pies get their own scale,
    // as session-anchored as the print scale: the busiest minute a price level saw
    // (`SummaryScale`), never the pies on screen. Under a fixed reference both return
    // the pinned quantity, so nothing on screen may rescale a mark.
    let summary_reference = if summarizing {
        history.bubble_summary_reference()
    } else {
        aggression_reference
    };

    let mut aggressions = marks.aggressions;
    if let Some(dots) = bar_dots {
        let pass = DotPass::new(history, &coverage, effective_grouping, dots);
        let drawn = done.iter().map(|bar| bar.drawn(pass, std::iter::empty()));
        let marks = bar_marks(pass, timeline, prices, drawn);
        aggressions = marks.aggressions;
        liquidity_events = marks.liquidity_events;
        dropped_liquidity_events = marks.dropped_liquidity_events;
        floored_quantity = marks.floored_quantity;
    }

    // Coverage primitives describe the depth layer, so a bubbles-only frame emits no
    // gap marks. The gap switch also covers the leading span before capture: it is one
    // row of the help.
    // Paint order once here, so each frame merges rather than sorts this half.
    model::order_marks(&mut aggressions, dots.is_some());
    let gaps = if depth_enabled && config.show_gaps {
        book_gaps(history, time_start, time_end, held_from_ms, |time_ms| {
            timeline.locate_clamped(time_ms).map(|x| x.normalized)
        })
    } else {
        Vec::new()
    };

    Ok(SettledProjection {
        enabled: true,
        summarized: summarizing,
        volume_dots: dots.is_some(),
        floored_quantity,
        cells: Arc::new(cells),
        tiles,
        aggressions,
        liquidity_events: Arc::new(liquidity_events),
        gaps: Arc::new(gaps),
        effective_grouping,
        heat_scale,
        aggression_reference,
        summary_reference,
        dropped_cells,
        folded_aggressions: marks.folded,
        dropped_liquidity_events,
        live_from_ms,
        live_events: handed.all,
        live_unmatched: handed.unmatched,
        live_events_through_ms: reductions.then_some(handed_through_ms),
        live_events_whole: read != BookRead::SoFar,
        open_dots: bar_dots.map(|_| open_dots),
    })
}

/// The marks of the bars `drawn`, whose dots and reductions are matched and
/// folded: the display floor, the safety cap and their place on the chart.
fn bar_marks(
    pass: DotPass<'_>,
    timeline: &BarTimeline,
    prices: PriceWindow,
    drawn: impl Iterator<Item = DrawnBar>,
) -> LiveMarks {
    let config = pass.history.config();
    let (dots, bars): (Vec<_>, Vec<_>) = drawn.unzip();
    let mut slot: Vec<_> = dots.into_iter().flatten().collect();
    let floor = config.bubbles.display_floor();
    let floored_quantity = floor.floored(slot.iter().map(|dot| dot.quantity));
    slot.retain(|dot| floor.shows(dot.quantity));
    let mut events: Vec<&LiquidityEvent> = bars.iter().flat_map(|bar| bar.iter()).collect();
    let limit = config.max_visible_cells;
    let dropped_liquidity_events = cap_reductions(&mut events, limit, |event| cap_fields(event));
    let tier = TierClusters {
        tape: Vec::new(),
        slot,
        tape_facts: None,
    };
    LiveMarks {
        aggressions: tier_primitives(
            tier,
            timeline,
            prices,
            SizeScale::of(pass.history, true),
            Some(pass.dots),
        ),
        liquidity_events: event_primitives(
            events.into_iter().cloned(),
            timeline,
            prices,
            pass.slots,
        ),
        dropped_liquidity_events,
        floored_quantity,
        ..LiveMarks::default()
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

/// [`project_live`], continuing `previous`, the native tape of the last
/// publication, where that is exact: its cells before its seal are copied and only
/// the prints after the seal are folded, so a wide tape window costs a pass
/// what a narrow one does. The marks are the ones [`project_live`] builds.
#[must_use]
pub fn project_live_after(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    settled: &SettledProjection,
    dots: Option<&VolumeDots>,
    previous: Option<&TapeFacts>,
) -> LiveMarks {
    let mut fold = LaneFold::default();
    project_live_folded(
        history, timeline, prices, settled, dots, previous, &mut fold, false,
    )
    .0
}

/// [`project_live_after`] on the lane `fold` its worker keeps between
/// requests, so an averaged lane folds only the runs closed since the last.
/// With `leave_tape_marks`, a native tape's marks are not built: the painter
/// places its dots from the cells ([`LiveMarks::tape_facts`]), which the
/// frame seals, and only their count and price span are kept
/// ([`LiveMarks::unbuilt`]). Beside the marks, what the pass did with the
/// native tape; `None` when it folded none.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn project_live_folded(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    settled: &SettledProjection,
    dots: Option<&VolumeDots>,
    previous: Option<&TapeFacts>,
    fold: &mut LaneFold,
    leave_tape_marks: bool,
) -> (LiveMarks, Option<TapeFold>) {
    let config = history.config();
    if !settled.enabled || !config.any_layer_enabled() {
        return (LiveMarks::default(), None);
    }
    let live_now_x = timeline
        .live_now_position()
        .map(|position| position.normalized);
    let (cells, dropped_cells, current_book) = lane_heat::project_lane_heat_scaled(
        history,
        timeline,
        prices,
        settled.effective_grouping,
        fold,
    );
    let heat_column_ms = fold.column_ms;
    let gaps = lane_heat::lead_gaps(history, timeline);
    // No boundary means no bar is represented at all, so there is no live half
    // to draw — and no reason to walk the retained tape looking for one.
    // Hidden bubbles are not a reason to skip: prints still label reductions as
    // aggression-aligned, so they are clustered and matched, and only marks drop later.
    let Some(live_from_ms) = settled.live_from_ms else {
        return (
            LiveMarks {
                live_now_x,
                cells,
                gaps,
                dropped_cells,
                heat_column_ms,
                current_book,
                ..LiveMarks::default()
            },
            None,
        );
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
    if let Some((dots, open_dots)) = dots.zip(settled.open_dots.as_ref()) {
        let from_ms = open_dots.iter().map(|bar| bar.through_ms).min();
        let after_handed = from_ms.map_or_else(Vec::new, |from_ms| {
            // A bar on the slice's edge still settles by what came after it.
            let end_ms = history.latest_book_ms().map(|ms| ms.saturating_add(1));
            let read = (history, end_ms);
            tape_reuse::reductions_after_handed(read, prices, settled, &coverage, from_ms)
        });
        let pass = DotPass::new(history, &coverage, settled.effective_grouping, dots);
        let drawn = open_dots.iter().map(|bar| {
            let rest = settled.live_events.iter_since(bar.through_ms);
            bar.drawn(pass, rest.chain(&after_handed))
        });
        let marks = LiveMarks {
            live_now_x,
            cells,
            gaps,
            dropped_cells,
            heat_column_ms,
            current_book,
            ..bar_marks(pass, timeline, prices, drawn)
        };
        return (marks, None);
    }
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
    let reuse = native.as_ref().map(|native| {
        previous
            .ok_or(TapeRefold::Unsealed)
            .and_then(|previous| tape_reuse::reusable_through(previous, native))
    });
    let tape_fold = reuse.as_ref().map(|reuse| {
        reuse
            .as_ref()
            .map_or_else(|cause| TapeFold::Refolded(*cause), |_| TapeFold::Continued)
    });
    let continuation = reuse.and_then(Result::ok);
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
            // With no print to match, only what is drawn without one.
            let handed = if tier.tape.is_empty() && tier.slot.is_empty() {
                &settled.live_unmatched
            } else {
                &settled.live_events
            };
            let mut events = tape_reuse::live_reductions(
                (history, timeline),
                prices,
                (settled, handed),
                &coverage,
                live_from_ms,
            );
            correlate_tier(&mut events, &mut tier, config, summarizing);
            (events, None)
        }
    };
    let mut floor = ReductionFloor::new(history);
    events.retain(|event| floor.shows(event));
    let dropped_liquidity_events =
        cap_reductions(&mut events, config.max_visible_cells, cap_fields);
    // On a candle beside a native tape, as the settled half draws it there.
    let alone: Option<Vec<u64>> = native.is_some().then(|| {
        let alone = events.iter().filter(|event| floor.shows_unmatched(event));
        let mut ids: Vec<u64> = alone.map(|event| event.event_id).collect();
        ids.sort_unstable();
        ids
    });
    let mut liquidity_events =
        event_primitives(events, timeline, prices, settled.effective_grouping);
    if let Some(alone) = alone {
        for event in &mut liquidity_events {
            let shown = alone.binary_search(&event.event_id).is_ok();
            event.on_candles = shown.then_some(LiquidityEvidence::DepthOnly);
        }
    }
    let (prints_scale, slots_scale) = SizeScale::of(history, dots.is_some());
    let (mut marks, floored) = refine_tier(
        tier,
        config,
        prints_scale,
        timeline,
        settled.effective_grouping,
        summarizing,
        dots.map(|dots| (dots, DotHorizon::of(history))),
    );
    let mut floored_quantity: Decimal = floored.iter().map(|(_, quantity)| quantity).sum();
    // Only the native tape's marks are left unbuilt, and only it continues.
    let leaves_marks = native.is_some() && leave_tape_marks;
    let display_floor = config.bubbles.display_floor();
    let copied = previous
        .zip(through_ms)
        .zip(dots)
        .map(|((previous, through_ms), dots)| tape_reuse::CopiedCells {
            previous,
            from_ms: lane_from_ms,
            through_ms,
            evicted_through_ms: history.evicted_through_ms(),
            window_ms: dots.tape_window_ms,
        });
    if let Some(copied) = copied {
        floored_quantity +=
            tape_reuse::continue_tape(&mut marks, copied, display_floor, leaves_marks);
    }
    let tape_facts = marks.tape_facts.take().map(|fresh| {
        let clusters = match copied {
            Some(copied) => copied.continued(fresh),
            None => fresh.into(),
        };
        let floored_quantity =
            display_floor.floored(clusters.iter().map(|cluster| cluster.quantity));
        Arc::new(TapeFacts {
            clusters,
            evicted_through_ms: history.evicted_through_ms(),
            floored_quantity,
            opening_bursts: history.opening_bursts().to_vec(),
            floor: display_floor,
            seal: None,
            carry: carry.map(Arc::new),
        })
    });
    // This half carries marks for *both* panes (tape prints and, with the summary on,
    // the forming bar's slot marks), folded apart: the renderer clips, sizes and gates
    // per pane, so a merged mark would be wrong in both.
    // Dots carry the typed scale the settled half carries; the painter sizes
    // each pane on screen.
    let unbuilt = native.as_ref().filter(|_| leaves_marks).map(|native| {
        // The copied marks were left in `previous` (`continue_tape`).
        let copied = copied
            .into_iter()
            .flat_map(|copied| copied.shown(display_floor));
        tiers::native_tape_summary(
            copied.chain(std::mem::take(&mut marks.tape).iter()),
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

    let marks = LiveMarks {
        aggressions: tape_marks,
        tape_facts,
        liquidity_events,
        dropped_liquidity_events,
        folded_aggressions,
        floored_quantity,
        live_now_x,
        cells,
        gaps,
        dropped_cells,
        heat_column_ms,
        current_book,
        unbuilt,
    };
    (marks, tape_fold)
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

/// One reduction through [`ReductionFloor`].
#[cfg(test)]
fn shows_reduction(event: &LiquidityEvent, history: &LiquidityHistory) -> bool {
    ReductionFloor::new(history).shows(event)
}

/// Whether a reduction is worth a marker. Display floors: an unattributed
/// pull must be deep (fraction of its level, or a full pull) AND big (share of
/// the book's reference) to draw; aligned reductions are exempt, and the cap
/// keeps them ahead of unattributed ones, so a bubble can only point at a
/// hidden event where aligned events alone exceed the cap (reported via the
/// dropped counters).
///
/// The size floor reads the scale the book had when the pull happened
/// ([`LiquidityHistory::heat_scale_at`]), or the trader's pinned maximum, never
/// the visible slice: keyed to the screen, a pan or a zoom moved the floor and
/// the same pull blinked in and out. Before any book was measured there is no
/// scale to share, so only the depth floor applies.
///
/// The per-layer display switches apply after correlation, so bubbles keep
/// their matched evidence (and their consumption marks) even when the
/// depletion markers themselves are hidden.
///
/// The pull share is read once, and a scale's top size is computed once for
/// a run of reductions under the same scale, so a window of thousands costs
/// what its scale steps do.
struct ReductionFloor<'a> {
    history: &'a LiquidityHistory,
    share: Decimal,
    /// The last scale's top band cut and the top size it gives.
    last: Option<(i32, Option<Decimal>)>,
}

impl<'a> ReductionFloor<'a> {
    fn new(history: &'a LiquidityHistory) -> Self {
        let share = Decimal::from_f32(history.config().min_unattributed_pull_share)
            .unwrap_or(Decimal::ZERO);
        Self {
            history,
            share,
            last: None,
        }
    }

    fn shows(&mut self, event: &LiquidityEvent) -> bool {
        match event.evidence {
            LiquidityEvidence::AggressionAligned => self.history.config().show_aligned_depletion,
            LiquidityEvidence::DepthOnly => self.shows_unmatched(event),
        }
    }

    /// Whether `event` is drawn with no print matched to it.
    fn shows_unmatched(&mut self, event: &LiquidityEvent) -> bool {
        let config = self.history.config();
        if !config.show_unattributed_reductions {
            return false;
        }
        if !(event.full_removal || event.fraction >= config.min_unattributed_reduction) {
            return false;
        }
        if self.share.is_zero() {
            return event.removed >= Decimal::ZERO;
        }
        let reference = match config.intensity_mode {
            IntensityMode::Fixed(maximum) => Some(maximum),
            IntensityMode::BookScale => {
                self.history
                    .heat_scale_at(event.timestamp_ms)
                    .and_then(|scale| match self.last {
                        Some((cut, top)) if cut == scale.cuts[14] => top,
                        _ => {
                            let top = scale.top_size();
                            self.last = Some((scale.cuts[14], top));
                            top
                        }
                    })
            }
        };
        event.removed >= reference.unwrap_or_default() * self.share
    }
}

/// Keep the `limit` reductions the safety cap ranks first (aligned
/// evidence, then the largest removal), in that order; returns how many it
/// dropped. `reduction` reads each item's ranked fields.
fn cap_reductions<T>(
    items: &mut Vec<T>,
    limit: usize,
    reduction: impl Fn(&T) -> (LiquidityEvidence, Decimal, i64, u64),
) -> usize {
    let dropped = items.len().saturating_sub(limit);
    if dropped > 0 {
        items.sort_by_key(|item| {
            let (evidence, removed, timestamp_ms, event_id) = reduction(item);
            event_cap_key(evidence, removed, timestamp_ms, event_id)
        });
        items.truncate(limit);
    }
    dropped
}

/// What [`cap_reductions`] ranks a matched reduction by.
fn cap_fields(event: &LiquidityEvent) -> (LiquidityEvidence, Decimal, i64, u64) {
    (
        event.evidence,
        event.removed,
        event.timestamp_ms,
        event.event_id,
    )
}

/// Place reductions on the chart.
fn event_primitives(
    events: impl IntoIterator<Item = LiquidityEvent>,
    timeline: &BarTimeline,
    prices: PriceWindow,
    grouping: EffectiveGrouping,
) -> Vec<LiquidityEventPrimitive> {
    // Each level's rows once: a busy window holds tens of thousands of
    // reductions on a few dozen levels.
    let mut rows = PriceRows::new(grouping, prices);
    events
        .into_iter()
        .filter_map(|event| {
            let x = timeline.locate(event.timestamp_ms)?.normalized;
            let (y0, y1) = rows.get(event.price_bucket)?;
            Some(event_primitive(event, x, y0, y1))
        })
        .collect()
}

/// One reduction drawn at `x` over the rows `y0..y1`.
fn event_primitive(event: LiquidityEvent, x: f64, y0: f64, y1: f64) -> LiquidityEventPrimitive {
    LiquidityEventPrimitive {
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
        on_candles: Some(event.evidence),
        x,
        y0,
        y1,
    }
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
pub(crate) mod tests;
