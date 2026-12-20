//! The native tape at a past instant: the live tape's own pipeline, cut to
//! the blocks a past window touches, so panning back costs the window and
//! never the history after it.

use std::sync::Arc;

use quantick_engine::Bar;

use super::constants::HELD_FOLD_PIECE_MS;
use super::model::price_span;
use super::past_book::BookRead;
use super::past_fold::{self, FoldRead, HeldFold, PastFold};
use super::past_heat::PastHeat;
use super::tiers::{SizeScale, TapeExecutionGeometry, native_tape_primitives};
use super::{
    DotHorizon, HeatmapProjection, NativeCells, PriceWindow, SettledProjection, TapeFacts, TapeKey,
    TierCut, TierGrouping, VolumeDots, cluster_tier, lane_grouping, refine_tier,
};
use crate::grouping::EffectiveGrouping;
use crate::history::LiquidityHistory;
use crate::interaction::AggressionCluster;
use crate::rebuild_cause::TapeFold;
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
    /// The native facts (`live` marks) and their exact tape facts; no marks
    /// without volume dots.
    pub projection: Arc<HeatmapProjection>,
    pub heat: Arc<PastHeat>,
}

impl PastTape {
    /// This stretch again for a window ending at `end_ms`, when a fold would
    /// give the same facts: same blocks and rungs, and either nothing in them
    /// can change (all prints delivered, none evicted) or `refolds_the_same`,
    /// the caller's word that the fold would read the same history and
    /// request it read last time. The book is read again, through `reads`,
    /// only when its price axis, grouping or lead moved, or a trail read
    /// before its book was recorded can now be read.
    #[must_use]
    pub(crate) fn reused_at(
        &self,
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
        reads: &mut BookRead<'_>,
    ) -> Option<Self> {
        let rungs = rungs_of(dots);
        let (block_ms, from_ms, until_ms) = past_span(end_ms, window_ms, rungs.0);
        let same = (block_ms, from_ms, until_ms, window_ms, rungs)
            == (
                self.block_ms,
                self.from_ms,
                self.until_ms,
                self.window_ms,
                self.rungs,
            );
        let frozen = self.settled_through_ms >= until_ms
            && retained_from_ms.is_none_or(|retained| retained <= from_ms);
        let (history, prices, grouping, lead) = book;
        (same && (frozen || refolds_the_same)).then(|| Self {
            end_ms,
            retained_from_ms,
            heat: if self.heat.fits(history, prices, grouping, lead) {
                Arc::clone(&self.heat)
            } else {
                reads.read(history, (from_ms, until_ms), lead, prices, grouping, None)
            },
            ..self.clone()
        })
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

/// A held tape's fold bounded to pieces of [`HELD_FOLD_PIECE_MS`], so a
/// first hold never folds the whole span in one worker pass.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FoldStep<'a> {
    /// Pieces this pass may fold
    /// ([`HELD_FOLD_PIECES_PER_PASS`](super::constants::HELD_FOLD_PIECES_PER_PASS)).
    pub(crate) pieces: usize,
    /// The held tape so far and where its fold stopped, `None` when whole:
    /// a stopped fold of the same span goes on from there.
    pub(crate) held: Option<(&'a PastTape, Option<i64>)>,
}

/// What one pass of a held tape's fold did, in pieces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FoldPass {
    /// Where its marks and book stop; `None` when it folded the whole span.
    pub(crate) through_ms: Option<i64>,
    /// Pieces of the span this pass reached past where the last one stopped.
    pub(crate) folded: usize,
    /// Pieces left before the span is whole.
    pub(crate) pending: usize,
}

impl FoldStep<'_> {
    /// This pass over the blocks `[from_ms, until_ms)` folded on `rungs`.
    /// Pieces count market time, never a clock, so the same history stops
    /// at the same instants on every machine.
    fn pass(self, (block_ms, from_ms, until_ms): (i64, i64, i64), rungs: (i64, i64)) -> FoldPass {
        let started_ms = match self.held {
            Some((tape, stopped_ms))
                if (tape.block_ms, tape.from_ms, tape.until_ms, tape.rungs)
                    == (block_ms, from_ms, until_ms, rungs) =>
            {
                match stopped_ms {
                    Some(stopped_ms) => stopped_ms,
                    // The whole span was folded: going on from it costs what
                    // changed since, not the span.
                    None => return FoldPass::default(),
                }
            }
            _ => from_ms,
        };
        let piece_ms = past_block_ms(HELD_FOLD_PIECE_MS, rungs.0);
        let pieces = |span_ms: i64| {
            usize::try_from(
                span_ms.max(0).div_euclid(piece_ms) + i64::from(span_ms.rem_euclid(piece_ms) > 0),
            )
            .unwrap_or(usize::MAX)
        };
        let reach_ms = started_ms.saturating_add(
            piece_ms.saturating_mul(i64::try_from(self.pieces.max(1)).unwrap_or(i64::MAX)),
        );
        let through_ms = (reach_ms < until_ms).then_some(reach_ms);
        let stop_ms = through_ms.unwrap_or(until_ms);
        FoldPass {
            through_ms,
            folded: pieces(stop_ms - started_ms),
            pending: pieces(until_ms - stop_ms),
        }
    }
}

/// Where the visible candles are, for the timeline the facts are placed on.
pub struct PastBars<'a> {
    pub first_bar_index: usize,
    pub closed: &'a [Bar],
    pub partial: Option<&'a Bar>,
}

/// Project the native tape for a window ending at `end_ms` through the live
/// tape's clustering, folding and flooring, beside the book kept over the same
/// blocks. Depth reductions are matched on the live tape alone; without volume
/// dots only the book is read.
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
/// marks and book stop where its pieces run out: a tape that stopped short
/// is the next step's to go on from, never one to draw.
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
    let pass = step.map_or_else(FoldPass::default, |step| {
        step.pass((block_ms, from_ms, until_ms), rungs)
    });
    let (projection, held) = match dots {
        Some(dots) => {
            let (projection, read, outcome) = past_marks(
                history,
                &bars,
                (from_ms, until_ms, window_ms, reference_ms),
                prices,
                settled,
                dots,
                (previous, pass.through_ms),
            );
            let projection = Arc::new(projection);
            let fold = read.of(&projection);
            (projection, Some(HeldFold { fold, outcome }))
        }
        None => (
            Arc::new(HeatmapProjection::empty(true, settled.effective_grouping)),
            None,
        ),
    };
    // The book is read on every fold: its trail, lines and gaps move with
    // the book wherever the blocks reach it ([`PastTape::reused_at`] keeps
    // it while they cannot), going on from its last read where it can.
    let heat = reads.read(
        history,
        (from_ms, until_ms),
        lead,
        book_prices,
        settled.effective_grouping,
        pass.through_ms,
    );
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

/// The native marks of the blocks `from_ms..until_ms`, folded on `dots`, or
/// of their part before `through_ms`; what [`past_fold::kept`] lets them
/// copy from `previous` is copied. A part is placed on the whole blocks'
/// timeline and walks as far as the whole fold, so it is the whole fold's
/// cells and marks before `through_ms`.
fn past_marks(
    history: &LiquidityHistory,
    bars: &PastBars<'_>,
    (from_ms, until_ms, window_ms, reference_ms): (i64, i64, i64, i64),
    prices: PriceWindow,
    settled: &SettledProjection,
    dots: &VolumeDots,
    (previous, through_ms): (Option<(&PastTape, &PastFold)>, Option<i64>),
) -> (HeatmapProjection, FoldRead, TapeFold) {
    let folded_until_ms = through_ms.map_or(until_ms, |through| through.min(until_ms));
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
    let kept = past_fold::kept(
        previous,
        history,
        dots,
        &coverage,
        (from_ms, folded_until_ms, reach_ms),
    );
    let outcome = past_fold::outcome(&kept);
    let kept = kept.ok();
    let (kept_from, kept_until) = kept
        .as_ref()
        .map_or((folded_until_ms, folded_until_ms), |kept| {
            (kept.from_ms, kept.until_ms)
        });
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
    let (before, shown_before) = fold((from_ms, kept_from));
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
    let (after, shown_after) = fold((kept_until, folded_until_ms));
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
        key: TapeKey::of(config, dots.tape_window_ms),
        recorded: history.counters().aggressions_recorded,
        reach_ms,
        coverage,
        placement,
        folded_until_ms,
    };
    (projection, read, outcome)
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
