//! The worker's native tape, folded again only after its seal.
//!
//! Cells before the previous publication's seal are final, so the live pass
//! keeps them, shared rather than copied ([`NativeCells`]), and folds only
//! later prints. Anything that could make an old
//! cell differ (another [`TapeKey`](crate::projection::TapeKey), coverage over what the
//! tape shows, a tape reaching further back, a horizon moving back, a print
//! behind the seal) refolds all.
//!
//! With depth evidence on, a reduction is allocated to the nearest prints of
//! its range on either side of the seal, so a publication also carries
//! ([`TapeCarry`]) its matched reductions and what each one near the seal gave
//! sealed prints. The seal is cut twice the correlation reach short of every
//! clock ([`seal_from_ms`]): nothing still to come can then reach a sealed
//! print, and the next pass resumes the allocation exactly where it stopped.

use std::collections::{BTreeMap, BTreeSet};

use rust_decimal::Decimal;

use crate::HeatmapConfig;
use crate::LiquidityHistory;
use crate::config::DisplayFloor;
use crate::grouping::{GroupingWindow, sweep_grouped_runs};
use crate::history::{CoverageSegment, RestingSide};
use crate::interaction::{
    AggressionCluster, LiquidityEvent, correlate_carried, liquidity_events, matchable,
};
use crate::projection::dots::window_start;
use crate::projection::tape_seal::window_run;
use crate::projection::tiers::TierClusters;
use crate::projection::{NativeCells, PriceWindow, SettledProjection, TapeFacts, VolumeDots};
use crate::rebuild_cause::TapeRefold;
use crate::timeline::BarTimeline;

/// What one live pass hands the next beside its native cells.
#[derive(Debug, Clone, PartialEq)]
pub struct TapeCarry {
    /// The coverage the cells' prints were keyed on.
    coverage: Vec<CoverageSegment>,
    /// The allocation the pass reached, when reductions were correlated.
    evidence: Option<CarriedEvidence>,
}

/// How far one pass allocated the live half's reductions.
#[derive(Debug, Clone, PartialEq)]
struct CarriedEvidence {
    /// The seal the allocation was cut at.
    through_ms: i64,
    /// Where the live half, and so the prints and reductions it matches, began.
    live_from_ms: i64,
    /// Every reduction up to and including this instant was known.
    complete_through_ms: i64,
    /// The visual grid and price window the reductions were swept on.
    bucket_width: Decimal,
    prices: PriceWindow,
    /// The latest cutoff retention or a cap had cut the book at.
    truncated_through_ms: Option<i64>,
    /// Whether every reduction of the live half was handed
    /// ([`SettledProjection::live_events_whole`]).
    whole: bool,
    /// The reductions the allocation gave a print, far enough before the
    /// seal to change no more, in time order.
    aligned: Vec<LiquidityEvent>,
    /// By id, what each reduction near the seal gave prints before it.
    sealed_share: BTreeMap<u64, Decimal>,
}

/// The continuation a live pass may take: the seal to fold after and, with
/// depth evidence on, the allocation to resume.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Continuation<'a> {
    pub(crate) through_ms: i64,
    evidence: Option<&'a CarriedEvidence>,
}

/// What a native live pass matches and carries.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NativeInputs<'a> {
    pub(crate) history: &'a LiquidityHistory,
    pub(crate) timeline: &'a BarTimeline,
    pub(crate) prices: PriceWindow,
    pub(crate) settled: &'a SettledProjection,
    pub(crate) dots: &'a VolumeDots,
    /// The coverage the pass keys prints on; empty while no book is drawn.
    pub(crate) coverage: &'a [CoverageSegment],
    pub(crate) live_from_ms: i64,
    pub(crate) lane_from_ms: i64,
}

/// Whether a live pass correlates reductions with prints at all.
pub(in crate::projection) fn evidence_on(
    config: &HeatmapConfig,
    coverage: &[CoverageSegment],
) -> bool {
    config.liquidity_events_enabled() && !coverage.is_empty()
}

/// Where the worker seals the tape it publishes. A correlation reach short of
/// the newest event; with depth evidence on, twice the reach short of the
/// oldest of the book, print and lane clocks, so neither a reduction nor a
/// print still to come can reach a sealed print, nor a reduction that did.
pub(crate) fn seal_from_ms(history: &LiquidityHistory, timeline: &BarTimeline) -> Option<i64> {
    let config = history.config();
    let reach = config.liquidity_correlation_ms.max(0);
    let evidence = config.depth_visible_anywhere()
        && config.liquidity_events_enabled()
        && history.coverage_segments().next().is_some();
    if !evidence {
        return history
            .latest_ms()
            .map(|latest| latest.saturating_sub(reach));
    }
    let edge = [
        history.latest_book_ms(),
        history.latest_print_ms(),
        timeline
            .timestamp_range()
            .map(|(_, end)| end.saturating_sub(1)),
    ]
    .into_iter()
    .flatten()
    .min()?;
    Some(
        edge.saturating_sub(reach.saturating_mul(2))
            .saturating_sub(1),
    )
}

/// Where the live pass must start folding prints again, when every native
/// cell before it can be copied from `previous`, the last publication's tape;
/// otherwise why the whole tape is folded again.
pub(crate) fn reusable_through<'a>(
    previous: &'a TapeFacts,
    inputs: &NativeInputs<'_>,
) -> Result<Continuation<'a>, TapeRefold> {
    let NativeInputs {
        history,
        dots,
        live_from_ms,
        lane_from_ms,
        ..
    } = *inputs;
    let (Some(seal), Some(carry)) = (previous.seal.as_ref(), previous.carry.as_deref()) else {
        return Err(TapeRefold::Unsealed);
    };
    let config = history.config();
    let reach = config.liquidity_correlation_ms.max(0);
    let evidence = carry.evidence.as_ref();
    refold_if(
        evidence.is_some() != evidence_on(config, inputs.coverage),
        TapeRefold::Evidence,
    )?;
    // A print near the seal may still pull a reduction across it; one this
    // far after it cannot (`seal_from_ms`).
    let fresh_from_ms = if evidence.is_some() {
        seal.through_ms.saturating_add(reach.saturating_mul(2))
    } else {
        seal.through_ms
    };
    let recorded = history.counters().aggressions_recorded;
    let fresh = (recorded.checked_sub(seal.recorded))
        .and_then(|fresh| usize::try_from(fresh).ok())
        .ok_or(TapeRefold::HistoryCut)?;
    let retained = history.aggression_count();
    let coverage_until = seal.through_ms.saturating_add(reach);
    if let Some(cause) = seal.key.refold(history, dots.tape_window_ms) {
        return Err(cause);
    }
    refold_if(
        !dots.native_tape || dots.tape_level_ticks != 1,
        TapeRefold::Level,
    )?;
    // Nothing the pass copies reads coverage before the live half, whose
    // sweeps begin a millisecond before it: a truncation cutting there
    // changes none of it.
    let coverage_from = live_from_ms.min(lane_from_ms).saturating_sub(1);
    let coverage_read = (coverage_from, coverage_until);
    refold_if(
        !clipped(inputs.coverage, coverage_read).eq(clipped(&carry.coverage, coverage_read)),
        TapeRefold::Coverage,
    )?;
    refold_if(
        !(seal
            .lane_from_ms
            .is_some_and(|previous| lane_from_ms >= previous)
            && live_from_ms <= lane_from_ms),
        TapeRefold::LaneStart,
    )?;
    refold_if(
        history.evicted_through_ms() < previous.evicted_through_ms || fresh > retained,
        TapeRefold::HistoryCut,
    )?;
    refold_if(
        !history.aggressions().skip(retained - fresh).all(|print| {
            window_start(print.timestamp_ms, dots.tape_window_ms) >= seal.through_ms
                && print.timestamp_ms >= fresh_from_ms
        }),
        TapeRefold::LatePrint,
    )?;
    let matched = evidence.is_none_or(|evidence| {
        let evicted = history.evicted_through_ms();
        evidence.through_ms == seal.through_ms
            && evidence.live_from_ms == live_from_ms
            && evidence.complete_through_ms >= coverage_until
            && evidence.bucket_width == inputs.settled.effective_grouping.bucket_width
            && evidence.prices == inputs.prices
            && evidence.whole == inputs.settled.live_events_whole
            && history
                .retention_start_ms()
                .is_none_or(|start| start < live_from_ms)
            // A reduction may be matched with any print of the live half,
            // so none of them may have gone.
            && (evicted == previous.evicted_through_ms
                || evicted.is_none_or(|evicted| evicted < live_from_ms))
    });
    refold_if(!matched, TapeRefold::Evidence)?;
    // A run or byte cap cutting the book inside the live half removes runs
    // its reductions were swept from, whatever the coverage still says.
    refold_if(
        evidence.is_some_and(|evidence| {
            let cut = history.truncated_through_ms();
            cut != evidence.truncated_through_ms && cut.is_some_and(|cut| cut >= live_from_ms)
        }),
        TapeRefold::Coverage,
    )?;
    Ok(Continuation {
        through_ms: seal.through_ms,
        evidence,
    })
}

fn refold_if(refolds: bool, cause: TapeRefold) -> Result<(), TapeRefold> {
    if refolds { Err(cause) } else { Ok(()) }
}

/// The coverage a print or reduction in `[from_ms, until_ms)` can be keyed
/// on. Two coverages that clip alike key every instant there alike, so a
/// truncation raising the first segment's start to a cutoff at or before
/// `from_ms` changes nothing a fold of that range read.
pub(in crate::projection) fn clipped(
    coverage: &[CoverageSegment],
    (from_ms, until_ms): (i64, i64),
) -> impl Iterator<Item = (u64, i64, Option<i64>)> + '_ {
    coverage
        .iter()
        .filter(move |segment| {
            segment.start_ms < until_ms && segment.end_ms.is_none_or(|end| end > from_ms)
        })
        .map(move |segment| {
            (
                segment.generation,
                segment.start_ms.max(from_ms),
                segment.end_ms.filter(|end| *end < until_ms),
            )
        })
}

/// The live half's reductions from `from_ms` that a print of `tier` can reach
/// or that are drawn without one: the ones the settled half handed over, and
/// those the book showed after it was cut.
///
/// A sweep yields the same reduction for every instant after its own start,
/// so the two never disagree, and the live half never waits for the settled
/// half's cadence to learn of a reduction.
pub(in crate::projection) fn live_reductions(
    (history, timeline): (&LiquidityHistory, &BarTimeline),
    prices: PriceWindow,
    settled: &SettledProjection,
    coverage: &[CoverageSegment],
    from_ms: i64,
    tier: &TierClusters,
) -> Vec<LiquidityEvent> {
    let after_handed =
        reductions_after_handed((history, timeline), prices, settled, coverage, from_ms);
    let mut events: Vec<LiquidityEvent> = Vec::new();
    if !tier.tape.is_empty() || !tier.slot.is_empty() {
        let reach = history.config().liquidity_correlation_ms;
        let tape = matchable(&tier.tape, reach);
        let slot = matchable(&tier.slot, reach);
        let near = |event: &&LiquidityEvent| tape(event) || slot(event);
        events.extend(
            settled
                .live_events
                .iter_since(from_ms)
                .filter(near)
                .cloned(),
        );
    }
    let near: BTreeSet<u64> = events.iter().map(|event| event.event_id).collect();
    let unmatched = settled.live_unmatched.iter_since(from_ms);
    events.extend(
        unmatched
            .filter(|event| !near.contains(&event.event_id))
            .cloned(),
    );
    events.sort_unstable_by_key(sweep_order);
    events.extend(after_handed);
    events
}

/// The order a sweep returns reductions in.
fn sweep_order(event: &LiquidityEvent) -> (i64, u64, RestingSide, Decimal) {
    (
        event.timestamp_ms,
        event.generation,
        event.side,
        event.price_bucket,
    )
}

/// The live half's reductions from `from_ms` the book showed after the
/// settled half was cut.
fn reductions_after_handed(
    (history, timeline): (&LiquidityHistory, &BarTimeline),
    prices: PriceWindow,
    settled: &SettledProjection,
    coverage: &[CoverageSegment],
    from_ms: i64,
) -> Vec<LiquidityEvent> {
    let (Some(through_ms), Some((_, end_ms)), true) = (
        settled.live_events_through_ms,
        timeline.timestamp_range(),
        evidence_on(history.config(), coverage),
    ) else {
        return Vec::new();
    };
    let start_ms = through_ms.max(from_ms.saturating_sub(1));
    let grouped = sweep_grouped_runs(
        history.runs_intersecting(start_ms, end_ms),
        coverage.iter(),
        settled.effective_grouping,
        GroupingWindow {
            start_ms,
            end_ms,
            open_run_end_ms: history.latest_book_ms().unwrap_or(end_ms),
            price_low: prices.low,
            price_high: prices.high,
        },
    );
    liquidity_events(&grouped.transitions)
}

/// Match the live half's reductions with the native tier's prints, resuming
/// `continuation`'s allocation when there is one, and drop the prints that
/// were there only to be matched: a print before the tape's first window
/// still takes its share of a reduction, wherever the lane begins.
///
/// Returns the live half's reductions a print was matched with and those drawn
/// without one, in time order, and what the next pass continues from.
pub(in crate::projection) fn match_native(
    tier: &mut TierClusters,
    inputs: &NativeInputs<'_>,
    continuation: Option<Continuation<'_>>,
) -> (Vec<LiquidityEvent>, Option<TapeCarry>) {
    let config = inputs.history.config();
    let reach = config.liquidity_correlation_ms.max(0);
    let window_ms = inputs.dots.tape_window_ms;
    // An allocation is carried forward only, never back behind its seal.
    let next_through_ms = seal_from_ms(inputs.history, inputs.timeline)
        .map(|from| window_start(from, window_ms))
        .filter(|next| continuation.is_none_or(|continuation| *next >= continuation.through_ms));
    let resumed = continuation.and_then(|continuation| {
        Some((
            continuation.evidence?,
            continuation.through_ms.saturating_sub(reach),
        ))
    });
    let no_share = BTreeMap::new();
    let (matched, from_ms, share) = match resumed {
        Some((evidence, band_from)) => (
            evidence.aligned.as_slice(),
            band_from.max(inputs.live_from_ms),
            &evidence.sealed_share,
        ),
        None => (&[][..], inputs.live_from_ms, &no_share),
    };
    let settled = inputs.settled;
    let after_handed = reductions_after_handed(
        (inputs.history, inputs.timeline),
        inputs.prices,
        settled,
        inputs.coverage,
        inputs.live_from_ms,
    );
    // The few a print can reach: a full book reduces thousands of times more
    // often than it trades.
    let reached = matchable(&tier.tape, reach);
    let mut fresh: Vec<LiquidityEvent> = (settled.live_events.iter_since(from_ms))
        .chain((after_handed.iter()).filter(|event| event.timestamp_ms >= from_ms))
        .filter(|event| share.contains_key(&event.event_id) || reached(event))
        .cloned()
        .collect();
    let held = correlate_carried(
        &mut fresh,
        &mut tier.tape,
        config.liquidity_correlation_ms,
        share,
        next_through_ms,
    );
    tier.tape
        .retain(|cell| window_start(cell.first_timestamp_ms, window_ms) >= inputs.lane_from_ms);
    let sealed_share: Option<BTreeMap<u64, Decimal>> = next_through_ms.map(|through_ms| {
        let band_from = through_ms.saturating_sub(reach);
        fresh
            .iter()
            .zip(held)
            .filter(|(event, held)| event.timestamp_ms >= band_from && *held > Decimal::ZERO)
            .map(|(event, held)| (event.event_id, held))
            .collect()
    });
    let mut events = matched.to_vec();
    events.extend((fresh.into_iter()).filter(|event| event.matched_quantity > Decimal::ZERO));
    let aligned: BTreeSet<u64> = events.iter().map(|event| event.event_id).collect();
    let carried = next_through_ms.map_or(0, |through_ms| {
        let band_from = through_ms.saturating_sub(reach);
        events.partition_point(|event| event.timestamp_ms < band_from)
    });
    let carried = events[..carried].to_vec();
    let unmatched = (settled.live_unmatched.iter_since(inputs.live_from_ms)).chain(&after_handed);
    events.extend(
        unmatched
            .filter(|event| !aligned.contains(&event.event_id))
            .cloned(),
    );
    events.sort_unstable_by_key(sweep_order);
    let carry = if evidence_on(config, inputs.coverage) {
        carried_evidence(inputs, next_through_ms.zip(sealed_share), carried).map(|evidence| {
            TapeCarry {
                coverage: inputs.coverage.to_vec(),
                evidence: Some(evidence),
            }
        })
    } else {
        Some(TapeCarry {
            coverage: inputs.coverage.to_vec(),
            evidence: None,
        })
    };
    (events, carry)
}

/// The allocation a pass hands the next, cut at the seal in `cut`, `aligned`
/// the reductions it matched far enough before it.
fn carried_evidence(
    inputs: &NativeInputs<'_>,
    cut: Option<(i64, BTreeMap<u64, Decimal>)>,
    aligned: Vec<LiquidityEvent>,
) -> Option<CarriedEvidence> {
    let (through_ms, sealed_share) = cut?;
    let lane_end_ms = inputs.timeline.timestamp_range()?.1;
    Some(CarriedEvidence {
        through_ms,
        live_from_ms: inputs.live_from_ms,
        complete_through_ms: inputs
            .history
            .latest_book_ms()?
            .min(lane_end_ms.saturating_sub(1)),
        bucket_width: inputs.settled.effective_grouping.bucket_width,
        prices: inputs.prices,
        truncated_through_ms: inputs.history.truncated_through_ms(),
        whole: inputs.settled.live_events_whole,
        aligned,
        sealed_share,
    })
}

/// The sealed cells of a previous publication a continued pass keeps.
#[derive(Debug, Clone, Copy)]
pub(in crate::projection) struct CopiedCells<'a> {
    pub(in crate::projection) previous: &'a TapeFacts,
    /// The lane's start: no earlier window is copied.
    pub(in crate::projection) from_ms: Option<i64>,
    /// The seal: the last window copied ends before it.
    pub(in crate::projection) through_ms: i64,
    /// The eviction horizon: no window it has passed is copied.
    pub(in crate::projection) evicted_through_ms: Option<i64>,
    /// The native tape's window width.
    pub(in crate::projection) window_ms: i64,
}

impl<'a> CopiedCells<'a> {
    /// Where, in the previous publication's cells, the windows from the lane
    /// start up to the seal that the eviction horizon has not passed lie.
    /// Cells are in window order, so the horizon cuts a prefix of the run.
    fn kept(self) -> std::ops::Range<usize> {
        let (horizon, window_ms) = (self.evicted_through_ms, self.window_ms);
        let from_ms = self.from_ms.unwrap_or(i64::MIN);
        let cells = &self.previous.clusters;
        let window = |cell: &AggressionCluster| window_start(cell.first_timestamp_ms, window_ms);
        let run = window_run(self.previous, from_ms, self.through_ms, window_ms);
        let unevicted = horizon.map_or(0, |horizon| {
            cells.partition_point(|cell| window(cell) <= horizon)
        });
        unevicted.clamp(run.start, run.end)..run.end
    }

    /// The cells of the windows from the lane start up to the seal that the
    /// eviction horizon has not passed.
    pub(in crate::projection) fn cells(self) -> impl Iterator<Item = &'a AggressionCluster> {
        self.previous.clusters.range(self.kept()).iter()
    }

    /// The copied cells the display floor shows.
    pub(in crate::projection) fn shown(
        self,
        floor: DisplayFloor,
    ) -> impl Iterator<Item = &'a AggressionCluster> {
        self.cells().filter(move |cell| floor.shows(cell.quantity))
    }

    /// The copied cells, shared with the previous publication, followed by
    /// the `fresh` ones this pass folded after the seal.
    pub(in crate::projection) fn continued(self, fresh: Vec<AggressionCluster>) -> NativeCells {
        NativeCells::continued(&self.previous.clusters, self.kept(), fresh)
    }
}

/// Put the `copied` cells in front of the freshly folded marks, unless
/// `facts_only`, under the display floor; the facts take them shared
/// ([`CopiedCells::continued`]). A worker that leaves the sealed tape's
/// marks unbuilt passes `facts_only`: it reads the copied marks from the
/// previous publication again ([`CopiedCells::shown`]) and never clones
/// them. Returns the quantity the floor keeps off the canvas among the
/// copied cells.
pub(in crate::projection) fn continue_tape(
    marks: &mut TierClusters,
    copied: CopiedCells<'_>,
    floor: DisplayFloor,
    facts_only: bool,
) -> Decimal {
    let floored = floor.floored(copied.cells().map(|cell| cell.quantity));
    if !facts_only {
        marks.tape.splice(0..0, copied.shown(floor).cloned());
    }
    floored
}

#[cfg(test)]
#[path = "tape_reuse_tests.rs"]
mod tests;
