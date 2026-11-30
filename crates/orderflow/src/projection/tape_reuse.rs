//! The worker's native tape, folded again only after its seal.
//!
//! Cells before the previous publication's seal are final, so the live pass
//! copies them and folds only later prints. Anything that could make an old
//! cell differ (configuration, window or grid, depth evidence, a tape reaching
//! further back, a horizon moving back, a print behind the seal) refolds all.

use rust_decimal::Decimal;

use super::dots::{native_grouping, window_start};
use super::tape_seal::window_run;
use super::tiers::TierClusters;
use super::{SettledProjection, TapeFacts, VolumeDots};
use crate::HeatmapConfig;
use crate::history::{CoverageSegment, LiquidityHistory};
use crate::interaction::AggressionCluster;

/// The publication a live pass may continue from.
#[derive(Debug, Clone, Copy)]
pub struct TapeReuse<'a> {
    pub previous: &'a TapeFacts,
    /// The worker's configuration revision now.
    pub revision: u64,
}

/// Where the live pass must start folding prints again, when every native
/// cell before it can be copied from `reuse`; `None` folds the whole tape.
pub(crate) fn reusable_through(
    reuse: TapeReuse<'_>,
    history: &LiquidityHistory,
    lane_from_ms: Option<i64>,
    settled: &SettledProjection,
    dots: Option<&VolumeDots>,
    coverage: &[CoverageSegment],
    live_from_ms: i64,
) -> Option<i64> {
    let seal = reuse.previous.seal.as_ref()?;
    let dots = dots?;
    let lane_from_ms = lane_from_ms?;
    let recorded = history.counters().aggressions_recorded;
    let fresh = usize::try_from(recorded.checked_sub(seal.recorded)?).ok()?;
    let retained = history.aggression_count();
    (seal.revision == reuse.revision
        && seal.window_ms == dots.tape_window_ms
        && seal.native_width == native_grouping(history.config()).bucket_width
        && dots.native_tape
        && dots.tape_level_ticks == 1
        && coverage.is_empty()
        && settled.live_events.is_empty()
        && seal
            .lane_from_ms
            .is_some_and(|previous| lane_from_ms >= previous)
        && live_from_ms <= lane_from_ms
        && history.evicted_through_ms() >= reuse.previous.evicted_through_ms
        && fresh <= retained
        && history
            .aggressions()
            .skip(retained - fresh)
            .all(|print| window_start(print.timestamp_ms, dots.tape_window_ms) >= seal.through_ms))
    .then_some(seal.through_ms)
}

/// Put the cells copied from `previous` in front of the freshly folded ones,
/// under the fold's rules (lane start, eviction horizon, display floor).
/// Returns the quantity the floor keeps off the canvas among the copied cells.
pub(super) fn continue_tape(
    marks: &mut TierClusters,
    previous: &TapeFacts,
    through_ms: i64,
    lane_from_ms: Option<i64>,
    evicted_through_ms: Option<i64>,
    window_ms: i64,
    config: &HeatmapConfig,
) -> Decimal {
    let window = |cell: &AggressionCluster| window_start(cell.first_timestamp_ms, window_ms);
    let from_ms = lane_from_ms.unwrap_or(i64::MIN);
    let kept: Vec<AggressionCluster> = window_run(previous, from_ms, through_ms, window_ms)
        .iter()
        .filter(|cell| evicted_through_ms.is_none_or(|horizon| window(cell) > horizon))
        .cloned()
        .collect();
    let floor = config.bubbles.min_quantity_decimal();
    let floored = floor.map_or(Decimal::ZERO, |floor| {
        kept.iter()
            .filter(|cell| cell.quantity < floor)
            .map(|cell| cell.quantity)
            .sum()
    });
    let shown = kept
        .iter()
        .filter(|cell| floor.is_none_or(|floor| cell.quantity >= floor))
        .cloned();
    marks.tape.splice(0..0, shown);
    if let Some(facts) = marks.tape_facts.as_mut() {
        facts.splice(0..0, kept);
    }
    floored
}
