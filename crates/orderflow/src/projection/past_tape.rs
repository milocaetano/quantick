//! The native tape at a past instant: the live tape's own pipeline, cut to
//! the blocks a past window touches, so panning back costs the window and
//! never the history after it.

use std::sync::Arc;

use quantick_engine::Bar;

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
                reads.read(history, (from_ms, until_ms), lead, prices, grouping)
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
    )
    .map(|(tape, _)| tape)
}

/// [`project_past_tape`], copying from `previous`, the held tape and what
/// its marks were folded from, every cell and mark a fold would give the
/// same (`past_fold.rs`), its book read through `reads` (`past_book.rs`).
/// With volume dots, also what this fold read and did. The marks are
/// folded on `prices.0`, the book read on `prices.1`.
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
) -> Option<(PastTape, Option<HeldFold>)> {
    let latest = history.latest_ms()?;
    let end_ms = end_ms.min(latest);
    let window_ms = window_ms.max(1);
    let rungs = rungs_of(dots);
    let (block_ms, from_ms, until_ms) = past_span(end_ms, window_ms, rungs.0);
    let (projection, held) = match dots {
        Some(dots) => {
            let (projection, read, outcome) = past_marks(
                history,
                &bars,
                (from_ms, until_ms, window_ms, reference_ms),
                prices,
                settled,
                dots,
                previous,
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
    ))
}

/// The native marks of the blocks `from_ms..until_ms`, folded on `dots`;
/// what [`past_fold::kept`] lets them copy from `previous` is copied.
fn past_marks(
    history: &LiquidityHistory,
    bars: &PastBars<'_>,
    (from_ms, until_ms, window_ms, reference_ms): (i64, i64, i64, i64),
    prices: PriceWindow,
    settled: &SettledProjection,
    dots: &VolumeDots,
    previous: Option<(&PastTape, &PastFold)>,
) -> (HeatmapProjection, FoldRead, TapeFold) {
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
        (from_ms, until_ms, reach_ms),
    );
    let outcome = past_fold::outcome(&kept);
    let kept = kept.ok();
    let (kept_from, kept_until) = kept
        .as_ref()
        .map_or((until_ms, until_ms), |kept| (kept.from_ms, kept.until_ms));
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
    let (mut clusters, shown_before) = fold((from_ms, kept_from));
    let none = NativeCells::default();
    let copied_cells = kept
        .as_ref()
        .and_then(|kept| kept.tape.projection.tape_facts.as_deref())
        .map_or(none.range(0..0), |facts| {
            let cells = &facts.clusters;
            let first = |until_ms| cells.partition_point(|cell| cell.first_timestamp_ms < until_ms);
            cells.range(first(kept_from)..first(kept_until))
        });
    clusters.reserve(copied_cells.len());
    clusters.extend(copied_cells.iter().cloned());
    let (after, shown_after) = fold((kept_until, until_ms));
    clusters.extend(after);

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
        clusters: clusters.into(),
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
