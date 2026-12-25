//! The native tape at a past instant: the sealed cells of the blocks a past
//! window touches (`tape/seal/bubble_chunks.rs`), so panning back costs the
//! window and never the history after it.

use std::sync::Arc;

use quantick_engine::Bar;

use crate::LiquidityHistory;
use crate::grouping::EffectiveGrouping;
use crate::projection::bubble_chunks::{BubbleChunks, ChunkSource, FoldPass, past_block_ms};
use crate::projection::dots::window_start;
use crate::projection::fold::{FoldOrder, fold_to_budget, pane_budgets};
use crate::projection::model::price_span;
use crate::projection::past_heat::PastHeat;
use crate::projection::tiers::{SizeScale, tier_primitives};
use crate::projection::{
    DotHorizon, HeatmapProjection, PriceWindow, SettledProjection, TapeFacts, TierCut,
    TierGrouping, VolumeDots, cluster_tier, lane_grouping, refine_tier,
};
use crate::rebuild_cause::TapeFold;
use crate::timeline::{BarTimeline, LiveEdge};

/// The rungs of a held tape drawn without volume dots.
const NO_DOT_RUNGS: (i64, i64) = (0, 0);

fn rungs_of(dots: Option<&VolumeDots>) -> (i64, i64) {
    dots.map_or(NO_DOT_RUNGS, |dots| {
        (dots.tape_window_ms, dots.tape_level_ticks)
    })
}

/// The grid block and the half-open stretch of whole blocks a window ending
/// at `end_ms` touches: `(block_ms, from_ms, until_ms)`.
#[must_use]
pub fn past_span(end_ms: i64, window_ms: i64, dot_window_ms: i64) -> (i64, i64, i64) {
    let block_ms = past_block_ms(window_ms, dot_window_ms);
    let from_ms = end_ms.saturating_sub(window_ms).div_euclid(block_ms) * block_ms;
    (
        block_ms,
        from_ms,
        (end_ms.div_euclid(block_ms) + 1) * block_ms,
    )
}

/// One past tape window and the native facts of every block it touches.
#[derive(Debug, Clone, PartialEq)]
pub struct PastTape {
    /// The instant the tape's right edge stands for.
    pub end_ms: i64,
    /// Market time the tape shows, ending at [`end_ms`](Self::end_ms).
    pub window_ms: i64,
    /// The grid the facts are read on: whole sealed chunks.
    pub block_ms: i64,
    /// Half-open stretch of market time the facts cover: whole blocks.
    pub from_ms: i64,
    pub until_ms: i64,
    /// A block ending at or before this instant can no longer change.
    pub settled_through_ms: i64,
    /// First instant the retained tape is complete from.
    pub retained_from_ms: Option<i64>,
    /// The dot rungs the facts were folded on: tape window and level ticks;
    /// `(0, 0)` without volume dots.
    pub rungs: (i64, i64),
    /// The native cells ([`TapeFacts::clusters`]), whose marks the pane
    /// draws from them; without volume dots, the live tape's own marks
    /// ([`past_prints`]).
    pub projection: Arc<HeatmapProjection>,
    pub heat: Arc<PastHeat>,
}

impl PastTape {
    /// Whether its book was read past its own blocks, as the reads after a
    /// colour switch are.
    pub(crate) fn reads_beside(&self) -> bool {
        self.heat.from_ms < self.from_ms.saturating_sub(self.heat.lead_ms)
    }

    /// This stretch again for a window ending at `end_ms`, when a fold would
    /// give the same facts and book: same blocks and rungs, either nothing in
    /// them can change (all prints delivered, none evicted) or
    /// `refolds_the_same`, the caller's word that the fold would read the
    /// same history and request it read last time, and a book that still
    /// fits ([`PastHeat::fits`]). A book whose price axis, grouping or lead
    /// moved, or whose trail can now read a book recorded since, is read
    /// again out of the sealed chunks (`past_book.rs`).
    /// The same `Arc` when only a retention start before `from_ms` moved, so
    /// eviction of prints the tape never held republishes nothing.
    #[must_use]
    pub(crate) fn reused_at(
        self: &Arc<Self>,
        (end_ms, window_ms): (i64, i64),
        dots: Option<&VolumeDots>,
        retained_from_ms: Option<i64>,
        book: (
            &LiquidityHistory,
            PriceWindow,
            EffectiveGrouping,
            (i64, bool),
        ),
        refolds_the_same: bool,
    ) -> Option<Arc<Self>> {
        let rungs = rungs_of(dots);
        let (block_ms, from_ms, until_ms) = past_span(end_ms, window_ms, rungs.0);
        // Marks without volume dots are placed on the lane ending at the
        // held end ([`past_prints`]): a new end places them again.
        let same = (block_ms, from_ms, until_ms, window_ms, rungs)
            == (
                self.block_ms,
                self.from_ms,
                self.until_ms,
                self.window_ms,
                self.rungs,
            )
            && (dots.is_some() || end_ms == self.end_ms);
        let frozen = self.settled_through_ms >= until_ms
            && retained_from_ms.is_none_or(|retained| retained <= from_ms);
        let (history, prices, grouping, lead) = book;
        let fits = self.heat.fits(history, prices, grouping, lead);
        if !(same && (frozen || refolds_the_same) && fits) {
            return None;
        }
        let before_span = |retained: Option<i64>| retained.is_some_and(|at| at <= from_ms);
        let retained_from_ms =
            if before_span(retained_from_ms) && before_span(self.retained_from_ms) {
                self.retained_from_ms
            } else {
                retained_from_ms
            };
        if (end_ms, retained_from_ms) == (self.end_ms, self.retained_from_ms) {
            return Some(Arc::clone(self));
        }
        Some(Arc::new(Self {
            end_ms,
            retained_from_ms,
            ..(**self).clone()
        }))
    }

    /// Where the window's prints traded, `(low, high)`: the axis a held tape fits.
    #[must_use]
    pub fn price_range(&self) -> Option<(f64, f64)> {
        let from = self.end_ms.saturating_sub(self.window_ms);
        let facts = self.projection.tape_facts.as_deref();
        let cells = facts.into_iter().flat_map(|facts| {
            let shown = facts.clusters.iter();
            shown.filter(|cell| facts.floor.shows(cell.quantity))
        });
        let cells = cells.map(|cell| (cell.first_timestamp_ms, cell.last_timestamp_ms, cell.price));
        let marks = self.projection.aggressions.iter();
        let marks = marks.map(|mark| (mark.first_timestamp_ms, mark.last_timestamp_ms, mark.price));
        price_span(
            (cells.chain(marks))
                .filter(|&(first, last, _)| last >= from && first <= self.end_ms)
                .map(|(.., price)| price),
        )
    }
}

/// Where the visible candles are, for the timeline the facts are placed on.
pub struct PastBars<'a> {
    pub first_bar_index: usize,
    pub closed: &'a [Bar],
    pub partial: Option<&'a Bar>,
}

/// The native tape for a window ending at `end_ms`, beside the book `heat`
/// reads over the blocks it is handed. With volume dots, its cells come out
/// of `chunks`, of which it folds at most `pieces`; a tape with any left is
/// partial, and the next call goes on. `prices` places the marks of a tape
/// without volume dots ([`past_prints`]). Depth reductions are matched on the
/// live tape alone.
#[allow(clippy::too_many_arguments)]
pub(crate) fn read_past_tape(
    history: &LiquidityHistory,
    bars: PastBars<'_>,
    (end_ms, window_ms, reference_ms): (i64, i64, i64),
    prices: PriceWindow,
    settled: &SettledProjection,
    dots: Option<&VolumeDots>,
    lead: (i64, bool),
    (chunks, pieces): (&mut BubbleChunks, usize),
    heat: impl FnOnce((i64, i64)) -> Arc<PastHeat>,
) -> Option<(PastTape, Option<TapeFold>, FoldPass)> {
    let latest = history.latest_ms()?;
    let end_ms = end_ms.min(latest);
    let window_ms = window_ms.max(1);
    let rungs = rungs_of(dots);
    let (block_ms, from_ms, until_ms) = past_span(end_ms, window_ms, rungs.0);
    let (projection, outcome, pass) = match dots {
        Some(dots) => {
            let read = (chunks, pieces);
            let blocks = (from_ms, until_ms, end_ms);
            let (projection, outcome, pass) =
                past_cells(history, &bars, blocks, (prices, settled), dots, read);
            (projection, Some(outcome), pass)
        }
        None => {
            let edge = (end_ms, window_ms, reference_ms);
            let marks = past_prints(history, &bars, edge, lead, prices, settled);
            (marks, None, FoldPass::default())
        }
    };
    Some((
        PastTape {
            end_ms,
            window_ms,
            block_ms,
            from_ms,
            until_ms,
            settled_through_ms: if pass.pending > 0 {
                PastTape::PARTIAL
            } else {
                latest.saturating_sub(window_ms)
            },
            retained_from_ms: history.tape_retained_from_ms(),
            rungs,
            projection: Arc::new(projection),
            heat: heat((from_ms, until_ms)),
        },
        outcome,
        pass,
    ))
}

/// The coverage the tape's prints are keyed on; empty while no book is drawn.
pub(crate) fn tape_coverage(history: &LiquidityHistory) -> Vec<crate::history::CoverageSegment> {
    if history.config().depth_visible_anywhere() {
        history.coverage_segments().cloned().collect()
    } else {
        Vec::new()
    }
}

/// The held tape without volume dots: the marks the live tape draws for the
/// prints of the window ending at `end_ms`, placed on the lane as the live
/// tape places them when its edge stood there, on the live half's rows
/// `prices`, and folded to its budget.
fn past_prints(
    history: &LiquidityHistory,
    bars: &PastBars<'_>,
    (end_ms, window_ms, reference_ms): (i64, i64, i64),
    (lead_ms, lead_capped): (i64, bool),
    prices: PriceWindow,
    settled: &SettledProjection,
) -> HeatmapProjection {
    let edge = LiveEdge {
        now_ms: end_ms,
        window_ms,
        reference_ms,
        on_newest_bar: false,
    };
    let timeline =
        BarTimeline::from_bars(bars.first_bar_index, bars.closed, bars.partial, Some(edge))
            .with_lane_lead_ms(lead_ms)
            .with_lane_lead_capped(lead_capped)
            .with_full_lane_coverage();
    let mut projection = HeatmapProjection::empty(true, settled.effective_grouping);
    let Some(lane_from_ms) = timeline.lane_start_ms() else {
        return projection;
    };
    let config = history.config();
    let coverage = tape_coverage(history);
    let tier = cluster_tier(
        history,
        &timeline,
        prices,
        &coverage,
        TierGrouping {
            slots: settled.effective_grouping,
            lane: lane_grouping(config),
        },
        TierCut {
            range: (Some(lane_from_ms), Some(end_ms.saturating_add(1))),
            tape_from_ms: Some(lane_from_ms),
            reach_ms: Some(end_ms.saturating_add(window_ms)),
            dots: None,
            match_before_tape: false,
        },
        false,
    );
    let scales = SizeScale::of(history, false);
    let grouping = settled.effective_grouping;
    let (tier, floored) = refine_tier(tier, config, scales.0, &timeline, grouping, false, None);
    let mut marks: Vec<_> = tier_primitives(tier, &timeline, prices, scales, None)
        .into_iter()
        .filter(|mark| mark.live)
        .collect();
    let (_, lane_budget) = pane_budgets(config.max_aggression_primitives, &config.live_lane);
    fold_to_budget(
        &mut marks,
        lane_budget,
        FoldOrder::OldestFirst,
        scales.0,
        None,
    );
    projection.aggressions = marks;
    projection.price_window = Some(prices);
    projection.floored_quantity = floored.iter().map(|(_, quantity)| quantity).sum();
    projection.aggression_reference = settled.aggression_reference;
    projection.summary_reference = settled.summary_reference;
    projection
}

/// The native cells of the blocks `[from_ms, until_ms)` of a tape ending at
/// `end_ms`, read out of `chunks`: a cell reads only the prints of its own
/// window, their coverage and the eviction horizon, so a chunk's are the same
/// whatever window asks.
fn past_cells(
    history: &LiquidityHistory,
    bars: &PastBars<'_>,
    (from_ms, until_ms, end_ms): (i64, i64, i64),
    (prices, settled): (PriceWindow, &SettledProjection),
    dots: &VolumeDots,
    (chunks, pieces): (&mut BubbleChunks, usize),
) -> (HeatmapProjection, TapeFold, FoldPass) {
    let config = history.config();
    let coverage = tape_coverage(history);
    let fold = |(from_ms, until_ms): (i64, i64), reach_ms: Option<i64>| {
        let edge = LiveEdge {
            now_ms: until_ms,
            window_ms: until_ms - from_ms,
            reference_ms: until_ms - from_ms,
            on_newest_bar: false,
        };
        let timeline =
            BarTimeline::from_bars(bars.first_bar_index, bars.closed, bars.partial, Some(edge))
                .with_full_lane_coverage();
        let tier = cluster_tier(
            history,
            &timeline,
            prices,
            &coverage,
            TierGrouping {
                slots: settled.effective_grouping,
                lane: lane_grouping(config),
            },
            TierCut {
                range: (Some(from_ms), Some(until_ms)),
                tape_from_ms: Some(from_ms),
                reach_ms,
                dots: Some(dots),
                match_before_tape: false,
            },
            false,
        );
        let (marks, _) = refine_tier(
            tier,
            config,
            SizeScale::of(history, true).0,
            &timeline,
            settled.effective_grouping,
            false,
            Some((dots, DotHorizon::of(history))),
        );
        marks.tape_facts.unwrap_or_default()
    };
    let source = ChunkSource {
        history,
        dots,
        coverage: &coverage,
    };
    let anchor_ms = window_start(end_ms, dots.tape_window_ms);
    let (clusters, outcome, pass) =
        chunks.read(source, (from_ms, until_ms), anchor_ms, pieces, fold);
    let floor = config.bubbles.display_floor();
    let floored_quantity = floor.floored(clusters.iter().map(|cell| cell.quantity));
    let mut projection = HeatmapProjection::empty(true, settled.effective_grouping);
    projection.tape_facts = Some(Arc::new(TapeFacts {
        floored_quantity,
        clusters,
        evicted_through_ms: history.evicted_through_ms(),
        opening_bursts: history.opening_bursts().to_vec(),
        floor,
        seal: None,
        carry: None,
    }));
    projection.volume_dots = true;
    projection.floored_quantity = floored_quantity;
    projection.aggression_reference = settled.aggression_reference;
    projection.summary_reference = settled.summary_reference;
    (projection, outcome, pass)
}
