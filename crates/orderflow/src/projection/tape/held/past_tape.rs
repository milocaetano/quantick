//! The native tape at a past instant: the live tape's own pipeline, cut to
//! the blocks a past window touches, so panning back costs the window and
//! never the history after it.

use std::sync::Arc;

use quantick_engine::Bar;

use crate::LiquidityHistory;
use crate::config::DisplayFloor;
use crate::grouping::EffectiveGrouping;
use crate::interaction::AggressionCluster;
use crate::projection::constants::{HELD_BOOK_PIECES_PER_FOLD_PIECE, HELD_FOLD_PIECE_MS};
use crate::projection::dots::window_start;
use crate::projection::fold::{FoldOrder, fold_to_budget, pane_budgets};
use crate::projection::model::price_span;
use crate::projection::past_book::BookRead;
use crate::projection::past_fold::{self, FoldRead, HeldFold, Kept, PastFold};
use crate::projection::past_heat::PastHeat;
use crate::projection::tiers::{
    SizeScale, TapeExecutionGeometry, native_tape_primitives, tier_primitives,
};
use crate::projection::{
    DotHorizon, HeatmapProjection, NativeCells, PriceWindow, SettledProjection, TapeFacts, TapeKey,
    TierCut, TierGrouping, VolumeDots, cluster_tier, lane_grouping, refine_tier,
};
use crate::rebuild_cause::{TapeFold, TapeRefold};
use crate::timeline::{BarTimeline, LiveEdge};

/// The rungs of a held tape drawn without volume dots.
const NO_DOT_RUNGS: (i64, i64) = (0, 0);

fn rungs_of(dots: Option<&VolumeDots>) -> (i64, i64) {
    dots.map_or(NO_DOT_RUNGS, |dots| {
        (dots.tape_window_ms, dots.tape_level_ticks)
    })
}

/// Width of the grid past groups are frozen on: the window, rounded up to
/// whole native windows so no native window straddles two blocks.
#[must_use]
pub fn past_block_ms(window_ms: i64, dot_window_ms: i64) -> i64 {
    let dot = dot_window_ms.max(1);
    (window_ms.max(1) + dot - 1)
        .div_euclid(dot)
        .saturating_mul(dot)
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
    /// The grid past groups are frozen on ([`past_block_ms`]).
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
    /// The native facts (`live` marks) and their exact tape facts; without
    /// volume dots, the live tape's own marks ([`past_prints`]).
    pub projection: Arc<HeatmapProjection>,
    pub heat: Arc<PastHeat>,
}

impl PastTape {
    /// This stretch again for a window ending at `end_ms`, when a fold would
    /// give the same facts and book: same blocks and rungs, either nothing in
    /// them can change (all prints delivered, none evicted) or
    /// `refolds_the_same`, the caller's word that the fold would read the
    /// same history and request it read last time, and a book that still
    /// fits ([`PastHeat::fits`]). A book whose price axis, grouping or lead
    /// moved, or whose trail can now read a book recorded since, is read
    /// again by [`continue_past_tape`], in pieces when it is given a step.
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

    /// Where a fold in pieces starts: the end of the native window holding
    /// [`end_ms`](Self::end_ms), inside the blocks, so the stretch the pane
    /// shows nearest its right edge is folded and read first.
    #[must_use]
    pub fn fold_anchor_ms(&self) -> i64 {
        fold_anchor((self.end_ms, self.rungs.0), (self.from_ms, self.until_ms))
    }

    /// Where the window's prints traded, `(low, high)`: the axis a held tape fits.
    #[must_use]
    pub fn price_range(&self) -> Option<(f64, f64)> {
        let from = self.end_ms.saturating_sub(self.window_ms);
        price_span(
            self.projection
                .aggressions
                .iter()
                .filter(|mark| {
                    mark.last_timestamp_ms >= from && mark.first_timestamp_ms <= self.end_ms
                })
                .map(|mark| mark.price),
        )
    }
}

/// A held tape's fold bounded to pieces of [`HELD_FOLD_PIECE_MS`], so no
/// pass folds the whole span: a first hold, a pan that leaves the blocks,
/// a settings change or a price-axis move alike.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FoldStep<'a> {
    /// Pieces of marks this pass may fold
    /// ([`HELD_FOLD_PIECES_PER_PASS`](crate::projection::constants::HELD_FOLD_PIECES_PER_PASS));
    /// the book reads [`HELD_BOOK_PIECES_PER_FOLD_PIECE`] times as many.
    pub(crate) pieces: usize,
    /// The last whole held tape and what its marks were folded from, while
    /// the newest fold is still partial: what the two share is copied, so a
    /// fold that left its blocks folds only the stretch they never held.
    pub(crate) whole: Option<(&'a PastTape, &'a PastFold)>,
}

/// What one pass of a held tape's fold did, in pieces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FoldPass {
    /// Pieces of marks this pass folded; what it copied is not counted,
    /// and the book reads at most [`FoldStep::book_pieces`] a pass.
    pub(crate) folded: usize,
    /// Pieces left before the span is whole, marks or book.
    pub(crate) pending: usize,
}

impl FoldStep<'_> {
    /// Market time one piece covers on `rungs`, whole native windows.
    /// Pieces count market time, never a clock, so the same history stops
    /// at the same instants on every machine.
    pub(crate) fn piece_ms(rungs: (i64, i64)) -> i64 {
        past_block_ms(HELD_FOLD_PIECE_MS, rungs.0)
    }

    /// Pieces of book a pass that may fold `pieces` of marks reads.
    pub(crate) fn book_pieces(pieces: usize) -> usize {
        pieces
            .max(1)
            .saturating_mul(HELD_BOOK_PIECES_PER_FOLD_PIECE)
    }

    /// Market time the marks may fold this pass.
    pub(crate) fn marks_ms(self, rungs: (i64, i64)) -> i64 {
        Self::piece_ms(rungs).saturating_mul(i64::try_from(self.pieces.max(1)).unwrap_or(i64::MAX))
    }

    /// Market time the book may read this pass.
    pub(crate) fn book_ms(self, rungs: (i64, i64)) -> i64 {
        let pieces = Self::book_pieces(self.pieces);
        Self::piece_ms(rungs).saturating_mul(i64::try_from(pieces).unwrap_or(i64::MAX))
    }
}

/// Whole pieces of `piece_ms` in `span_ms`, a partial one counted whole.
fn pieces(span_ms: i64, piece_ms: i64) -> usize {
    let (span_ms, piece_ms) = (span_ms.max(0), piece_ms.max(1));
    usize::try_from(span_ms.div_euclid(piece_ms) + i64::from(span_ms.rem_euclid(piece_ms) > 0))
        .unwrap_or(usize::MAX)
}

/// [`PastTape::fold_anchor_ms`] of a tape ending at `end_ms` on native
/// windows of `dot_ms`, over the blocks `[from_ms, until_ms)`.
fn fold_anchor((end_ms, dot_ms): (i64, i64), (from_ms, until_ms): (i64, i64)) -> i64 {
    let dot_ms = dot_ms.max(1);
    window_start(end_ms, dot_ms)
        .saturating_add(dot_ms)
        .clamp(from_ms, until_ms)
}

/// What a fold of the blocks `[from_ms, until_ms)` folds around `copied`,
/// the windows it copies, with `budget_ms` of market time, all of it with
/// none: first the side of the copy `anchor_ms` lies on, the stretch before
/// it back from it unless the copy ends before the anchor, then the other
/// side. Past `free_from_ms` nothing was recorded to fold, so the budget
/// never stops there. Returns the two stretches it folds, `(before, after)`.
fn fold_around(
    (from_ms, until_ms): (i64, i64),
    (copied_from, copied_until): (i64, i64),
    budget_ms: Option<i64>,
    (anchor_ms, free_from_ms): (i64, i64),
) -> ((i64, i64), (i64, i64)) {
    let Some(budget_ms) = budget_ms else {
        return ((from_ms, copied_from), (copied_until, until_ms));
    };
    let (before_from, mut after_until) = if copied_until < anchor_ms {
        let after_until = copied_until.saturating_add(budget_ms).min(until_ms);
        let spent_ms = (after_until.min(free_from_ms) - copied_until).max(0);
        let before_from = (copied_from.saturating_sub((budget_ms - spent_ms).max(0))).max(from_ms);
        (before_from, after_until)
    } else {
        let before_from = copied_from.saturating_sub(budget_ms).max(from_ms);
        let left_ms = budget_ms - (copied_from - before_from);
        let after_until = copied_until.saturating_add(left_ms.max(0)).min(until_ms);
        (before_from, after_until)
    };
    if after_until >= free_from_ms {
        after_until = until_ms;
    }
    (
        (before_from, copied_from),
        (copied_until, after_until.max(copied_until)),
    )
}

/// The copy a fold goes on from, out of its last fold's and the last whole
/// tape's ([`past_fold::kept`]): the wider of those within `budget_ms` of
/// `anchor_ms`, so a fold in pieces reaches the anchor on its first pass;
/// and the other valid copy, which fills what the fold reaches inside it.
fn copies<'a>(
    [first, second]: [Option<Result<Kept<'a>, TapeRefold>>; 2],
    anchor_ms: i64,
    budget_ms: Option<i64>,
) -> (Result<Kept<'a>, TapeRefold>, Option<Kept<'a>>) {
    let first = first.unwrap_or(Err(TapeRefold::Unsealed));
    let near = |kept: Result<Kept<'a>, TapeRefold>| {
        kept.and_then(|kept| {
            let away_ms = (kept.from_ms - anchor_ms).max(anchor_ms - kept.until_ms);
            if budget_ms.is_some_and(|budget| away_ms > budget) {
                Err(TapeRefold::Moved)
            } else {
                Ok(kept)
            }
        })
    };
    let primary = match second {
        Some(second) => past_fold::wider(near(first), near(second)),
        None => near(first),
    };
    let chosen = primary
        .as_ref()
        .ok()
        .map(|kept| kept.tape as *const PastTape);
    let also = [first.ok(), second.and_then(Result::ok)]
        .into_iter()
        .flatten()
        .filter(|other| chosen != Some(other.tape as *const PastTape))
        .max_by_key(|other| other.until_ms - other.from_ms);
    (primary, also)
}

/// `range` cut where `also` copies it: `(before, copied, after)`, each
/// empty where `also` does not reach.
fn split_at_copy(
    (from_ms, until_ms): (i64, i64),
    also: Option<&Kept<'_>>,
) -> ((i64, i64), (i64, i64), (i64, i64)) {
    let Some(also) = also else {
        return (
            (from_ms, until_ms),
            (until_ms, until_ms),
            (until_ms, until_ms),
        );
    };
    let low = also.from_ms.clamp(from_ms, until_ms.max(from_ms));
    let high = also.until_ms.clamp(low, until_ms.max(low));
    ((from_ms, low), (low, high), (high, until_ms.max(high)))
}

/// A held tape a fold may copy from, and what its marks were folded from.
pub(crate) type FoldSource<'a> = (&'a PastTape, &'a PastFold);

/// Where the visible candles are, for the timeline the facts are placed on.
pub struct PastBars<'a> {
    pub first_bar_index: usize,
    pub closed: &'a [Bar],
    pub partial: Option<&'a Bar>,
}

/// Project the native tape for a window ending at `end_ms` through the live
/// tape's clustering, folding and flooring, beside the book kept over the same
/// blocks. Depth reductions are matched on the live tape alone; without volume
/// dots the marks are the live tape's own ([`past_prints`]).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn project_past_tape(
    history: &LiquidityHistory,
    bars: PastBars<'_>,
    end_ms: i64,
    window_ms: i64,
    reference_ms: i64,
    prices: PriceWindow,
    settled: &SettledProjection,
    dots: Option<&VolumeDots>,
    lead: (i64, bool),
) -> Option<PastTape> {
    continue_past_tape(
        history,
        bars,
        (end_ms, window_ms, reference_ms),
        (prices, prices),
        settled,
        dots,
        lead,
        None,
        &mut BookRead::new(None, &mut || None),
        None,
    )
    .map(|(tape, ..)| tape)
}

/// [`project_past_tape`], copying from `previous`, the held tape and what
/// its marks were folded from, every cell and mark a fold would give the
/// same (`past_fold.rs`), its book read through `reads` (`past_book.rs`).
/// With volume dots, also what this fold read and did. The marks are
/// folded on `prices.0`, the book read on `prices.1`. With a `step`, the
/// marks and book stop where its pieces run out, counted from where what
/// they copy or go on from ends: the marks nearest the tape's edge first,
/// the book from the blocks' start. A tape that stopped short is the next
/// step's to go on from; drawn, only beside the book nearest its edge.
#[allow(clippy::too_many_arguments)]
pub(crate) fn continue_past_tape(
    history: &LiquidityHistory,
    bars: PastBars<'_>,
    (end_ms, window_ms, reference_ms): (i64, i64, i64),
    (prices, book_prices): (PriceWindow, PriceWindow),
    settled: &SettledProjection,
    dots: Option<&VolumeDots>,
    lead: (i64, bool),
    previous: Option<(&PastTape, &PastFold)>,
    reads: &mut BookRead<'_>,
    step: Option<FoldStep<'_>>,
) -> Option<(PastTape, Option<HeldFold>, FoldPass)> {
    let latest = history.latest_ms()?;
    let end_ms = end_ms.min(latest);
    let window_ms = window_ms.max(1);
    let rungs = rungs_of(dots);
    let (block_ms, from_ms, until_ms) = past_span(end_ms, window_ms, rungs.0);
    let piece_ms = FoldStep::piece_ms(rungs);
    let (projection, held, marks) = match dots {
        Some(dots) => {
            let (projection, read, outcome, marks) = past_marks(
                history,
                &bars,
                (from_ms, until_ms, window_ms, reference_ms),
                fold_anchor((end_ms, rungs.0), (from_ms, until_ms)),
                prices,
                settled,
                dots,
                (previous, step.and_then(|step| step.whole)),
                step.map(|step| step.marks_ms(rungs)),
            );
            let projection = Arc::new(projection);
            let fold = read.of(&projection);
            (projection, Some(HeldFold { fold, outcome }), marks)
        }
        None => (
            Arc::new(past_prints(
                history,
                &bars,
                (end_ms, window_ms, reference_ms),
                lead,
                book_prices,
                settled,
            )),
            None,
            FoldPass::default(),
        ),
    };
    // The book is read on every fold: its trail, lines and gaps move with
    // the book wherever the blocks reach it ([`PastTape::reused_at`] keeps
    // it while they cannot), going on from its last read where it can.
    let (heat, (_, read_through)) = reads.read(
        history,
        (from_ms, until_ms),
        lead,
        book_prices,
        settled.effective_grouping,
        step.map(|step| step.book_ms(rungs)),
    );
    let read_until = read_through.unwrap_or(until_ms);
    let recorded_until = history
        .latest_book_ms()
        .map_or(from_ms, |latest| latest.min(until_ms));
    // The marks' pieces are the pass's measure; the book only keeps the
    // tape from being whole until it is read too.
    let pass = FoldPass {
        folded: marks.folded,
        pending: marks
            .pending
            .max(pieces(recorded_until - read_until, piece_ms)),
    };
    Some((
        PastTape {
            end_ms,
            window_ms,
            block_ms,
            from_ms,
            until_ms,
            settled_through_ms: latest.saturating_sub(window_ms),
            retained_from_ms: history.tape_retained_from_ms(),
            rungs,
            projection,
            heat,
        },
        held,
        pass,
    ))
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
    let coverage: Vec<_> = if config.depth_visible_anywhere() {
        history.coverage_segments().cloned().collect()
    } else {
        Vec::new()
    };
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

/// The native marks of the blocks `from_ms..until_ms`, folded on `dots`;
/// what [`past_fold::kept`] lets them copy from `previous` or, when it
/// copies more, from `whole`, the last whole held tape, is copied. With
/// `budget_ms`, only that much market time around the copy is folded
/// ([`fold_around`]), nearest `anchor_ms` first: a copy farther from it
/// than one budget is folded again from the anchor, so a hold or a pan
/// draws the stretch at its right edge after one pass. A part is placed on the whole blocks' timeline and
/// walks as far as the whole fold, so it is the whole fold's cells and
/// marks over the windows it covers ([`FoldRead::folded`]).
#[allow(clippy::too_many_arguments)]
fn past_marks(
    history: &LiquidityHistory,
    bars: &PastBars<'_>,
    (from_ms, until_ms, window_ms, reference_ms): (i64, i64, i64, i64),
    anchor_ms: i64,
    prices: PriceWindow,
    settled: &SettledProjection,
    dots: &VolumeDots,
    (previous, whole): (Option<FoldSource<'_>>, Option<FoldSource<'_>>),
    budget_ms: Option<i64>,
) -> (HeatmapProjection, FoldRead, TapeFold, FoldPass) {
    let edge = LiveEdge {
        now_ms: until_ms,
        window_ms: until_ms - from_ms,
        reference_ms,
        on_newest_bar: false,
    };
    let timeline =
        BarTimeline::from_bars(bars.first_bar_index, bars.closed, bars.partial, Some(edge))
            .with_full_lane_coverage();
    let config = history.config();
    let coverage: Vec<_> = if config.depth_visible_anywhere() {
        history.coverage_segments().cloned().collect()
    } else {
        Vec::new()
    };
    let reach_ms = until_ms.saturating_add(window_ms);
    let kept = |source| {
        past_fold::kept(
            source,
            history,
            dots,
            &coverage,
            (from_ms, until_ms, reach_ms),
        )
    };
    let last = kept(previous);
    let (kept, also) = copies(
        [Some(last), whole.map(|whole| kept(Some(whole)))],
        anchor_ms,
        budget_ms,
    );
    let outcome = past_fold::outcome(&kept);
    let kept = kept.ok();
    let (kept_from, kept_until) = kept
        .as_ref()
        .map_or((anchor_ms, anchor_ms), |kept| (kept.from_ms, kept.until_ms));
    // Only a refusal of the last pass grows the budget, never a copy left
    // because it lies far from the anchor.
    let refused = previous.filter(|_| kept.is_none() && last.is_err());
    let budget_ms = budget_ms.map(|budget| refold_budget(budget, refused, (from_ms, until_ms)));
    let free_from_ms = history.latest_ms().map_or(from_ms, |latest_ms| {
        window_start(latest_ms, dots.tape_window_ms).saturating_add(dots.tape_window_ms)
    });
    let (before_range, after_range) = fold_around(
        (from_ms, until_ms),
        (kept_from, kept_until),
        budget_ms,
        (anchor_ms, free_from_ms),
    );
    let split = |range: (i64, i64)| split_at_copy(range, also.as_ref());
    // Every range is walked as far as the whole fold would walk, so a print
    // delivered late is found by a part exactly when by the whole. Each part
    // gives its cells and, past the display floor, the ones drawn.
    let fold = |(range_from, range_until): (i64, i64)| {
        if range_from >= range_until {
            return (Vec::new(), Vec::new());
        }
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
                range: (Some(range_from), Some(range_until)),
                tape_from_ms: Some(from_ms),
                reach_ms: Some(reach_ms),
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
        (marks.tape_facts.unwrap_or_default(), marks.tape)
    };
    // A stretch is folded around what the other copy holds of it, whose
    // cells are those a fold gives, and copied in time order.
    let take = |range: (i64, i64)| {
        let (head, copy, tail) = split(range);
        let (mut cells, mut shown) = fold(head);
        let floor = config.bubbles.display_floor();
        copy_cells(also.as_ref(), copy, floor, (&mut cells, &mut shown));
        let (rest, shown_rest) = fold(tail);
        cells.extend(rest);
        shown.extend(shown_rest);
        (cells, shown)
    };
    let (before, shown_before) = take(before_range);
    let none = NativeCells::default();
    let (kept_cells, kept_range) = kept
        .as_ref()
        .and_then(|kept| kept.tape.projection.tape_facts.as_deref())
        .map_or((&none, 0..0), |facts| {
            let cells = &facts.clusters;
            let first = |until_ms| cells.partition_point(|cell| cell.first_timestamp_ms < until_ms);
            (cells, first(kept_from)..first(kept_until))
        });
    let copied_cells = kept_cells.range(kept_range.clone());
    let (after, shown_after) = take(after_range);
    // Cells kept from the front are shared, not cloned: a fold going on
    // piece by piece copies only what it adds.
    let clusters = if before.is_empty() {
        NativeCells::continued(kept_cells, kept_range, after)
    } else {
        let mut clusters = before;
        clusters.reserve(copied_cells.len() + after.len());
        clusters.extend(copied_cells.iter().cloned());
        clusters.extend(after);
        NativeCells::from(clusters)
    };

    let floor = config.bubbles.display_floor();
    let scale = SizeScale::of(history, true).0;
    let place = |cells: Vec<AggressionCluster>| {
        native_tape_primitives(cells, &timeline, prices, scale, dots)
    };
    let placement = TapeExecutionGeometry::resolve(&timeline, dots, prices);
    let aggressions = match kept.filter(|kept| kept.placement == placement.as_ref()) {
        Some(kept) => {
            let marks = &kept.tape.projection.aggressions;
            let range = copied(
                marks,
                |mark| mark.first_timestamp_ms,
                (kept_from, kept_until),
            );
            let mut aggressions = place(shown_before);
            aggressions.extend_from_slice(&marks[range]);
            aggressions.extend(place(shown_after));
            aggressions
        }
        None => {
            let shown = copied_cells
                .iter()
                .filter(|cell| floor.shows(cell.quantity))
                .cloned();
            native_tape_primitives(
                shown_before.into_iter().chain(shown).chain(shown_after),
                &timeline,
                prices,
                scale,
                dots,
            )
        }
    };
    let floored_quantity = floor.floored(clusters.iter().map(|cell| cell.quantity));
    let tape_facts = Arc::new(TapeFacts {
        floored_quantity,
        clusters,
        evicted_through_ms: history.evicted_through_ms(),
        opening_bursts: history.opening_bursts().to_vec(),
        floor,
        seal: None,
        carry: None,
    });
    let mut projection = HeatmapProjection::empty(true, settled.effective_grouping);
    projection.aggressions = aggressions;
    projection.tape_facts = Some(tape_facts);
    projection.volume_dots = true;
    projection.floored_quantity = floored_quantity;
    projection.aggression_reference = settled.aggression_reference;
    projection.summary_reference = settled.summary_reference;
    let read = FoldRead {
        key: TapeKey::of(history, dots.tape_window_ms),
        recorded: history.counters().aggressions_recorded,
        reach_ms,
        coverage,
        placement,
        folded: (before_range.0, after_range.1),
    };
    let pass = fold_pass(
        (before_range, after_range),
        (from_ms, until_ms, free_from_ms),
        also.as_ref(),
        FoldStep::piece_ms((dots.tape_window_ms, 0)),
    );
    (projection, read, outcome, pass)
}

/// `budget_ms` for a fold of the blocks `[from_ms, until_ms)` that could
/// not go on from `refused`, its last pass over them: grown by as much as
/// that pass reached, so a refusal that holds on every pass never keeps the
/// fold from being whole.
fn refold_budget(
    budget_ms: i64,
    refused: Option<FoldSource<'_>>,
    (from_ms, until_ms): (i64, i64),
) -> i64 {
    let reached_ms = refused
        .filter(|(tape, fold)| {
            (tape.from_ms, tape.until_ms) == (from_ms, until_ms)
                && fold.folded() != (from_ms, until_ms)
        })
        .map_or(0, |(_, fold)| fold.folded().1 - fold.folded().0);
    budget_ms.saturating_add(reached_ms)
}

/// The cells `also` copies over `[from_ms, until_ms)` onto `cells`, and
/// those past `floor` onto `shown`: what a fold of that stretch gives.
fn copy_cells(
    also: Option<&Kept<'_>>,
    (from_ms, until_ms): (i64, i64),
    floor: DisplayFloor,
    (cells, shown): (&mut Vec<AggressionCluster>, &mut Vec<AggressionCluster>),
) {
    let Some(facts) = also
        .and_then(|also| also.tape.projection.tape_facts.as_deref())
        .filter(|_| from_ms < until_ms)
    else {
        return;
    };
    let at = |until_ms| (facts.clusters).partition_point(|cell| cell.first_timestamp_ms < until_ms);
    for cell in facts.clusters.range(at(from_ms)..at(until_ms)).iter() {
        if floor.shows(cell.quantity) {
            shown.push(cell.clone());
        }
        cells.push(cell.clone());
    }
}

/// What a pass that folded `ranges` of the blocks `[from_ms, until_ms)`
/// did, in pieces of `piece_ms` counted over both sides together: market
/// time past `free_from_ms` was never recorded, and what `also` copied was
/// not folded, so neither costs a piece.
fn fold_pass(
    (before, after): ((i64, i64), (i64, i64)),
    (from_ms, until_ms, free_from_ms): (i64, i64, i64),
    also: Option<&Kept<'_>>,
    piece_ms: i64,
) -> FoldPass {
    let span = |(from, until): (i64, i64)| (until.min(free_from_ms) - from).max(0);
    let fresh = |range| {
        let (head, _, tail) = split_at_copy(range, also);
        span(head) + span(tail)
    };
    FoldPass {
        folded: pieces(fresh(before) + fresh(after), piece_ms),
        pending: pieces(
            span((from_ms, before.0)) + span((after.1, until_ms)),
            piece_ms,
        ),
    }
}

/// The items of `items`, in time order and never splitting a window, whose
/// window lies in `[from_ms, until_ms)`, both window starts.
fn copied<T>(
    items: &[T],
    first_ms: impl Fn(&T) -> i64,
    (from_ms, until_ms): (i64, i64),
) -> std::ops::Range<usize> {
    items.partition_point(|item| first_ms(item) < from_ms)
        ..items.partition_point(|item| first_ms(item) < until_ms)
}
