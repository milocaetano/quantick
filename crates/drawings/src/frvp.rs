//! Refresh pass for fixed-range volume profile drawings.
//!
//! The drawing owns *where* (two anchors, a bar range); the engine owns
//! *what* ([`quantick_engine::ProfileFold`] over that range's bars). Run once
//! per frame per pane before the drawings paint; it re-folds only when an
//! input changed, within [`RefreshInputs::budget`].

use crate::anchored::{ProfileInputs, ProfileRequest, RangeProfile};
use quantick_chart::state::ChartState;
use quantick_engine::{Bar, BarFootprint};

use crate::{DrawingTool, Drawings, FrvpPayload};

/// The registry id of the fixed-range-profile tool.
pub const TOOL_ID: &str = "fixed-range-profile";

/// How much folding one refresh pass may do: one per venue candle (joined as
/// a *range*, [`quantick_engine::ProfileFold::push_candle`]), one per ladder
/// row of a tape bar. At ~1.3 µs per candle (the `profile_fold` bench) ~2 ms,
/// sized for a 100k-candle chart with a liquidity map that already spends
/// ~10 ms per frame. Longer ranges take more passes. Never zero: a zero budget
/// folds nothing, forever. The per-pass read of the fold is not counted.
pub const DEFAULT_FOLD_BUDGET: usize = 1_500;

/// The budget a process runs with: [`DEFAULT_FOLD_BUDGET`], or the operator's
/// override (`QUANTICK_FRVP_FOLD_BUDGET`, read by the window). A non-positive
/// or unparseable override is refused rather than guessed, and the default
/// stands.
#[must_use]
pub fn fold_budget(explicit: Option<&str>) -> usize {
    explicit
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|budget| *budget > 0)
        .unwrap_or(DEFAULT_FOLD_BUDGET)
}

/// Everything one refresh reads. The partial ladder is the pane's throttled
/// snapshot, so the forming bar re-merges at that cadence, never per paint.
pub struct RefreshInputs<'a> {
    pub state: &'a ChartState,
    /// How much folding one pass may do; injected so a test states its budget
    /// and an env var cannot change what the suite means.
    pub budget: usize,
    /// The venue-history candles behind the tape, one per prefix slot, oldest
    /// first. With `approximate_history` on each joins as a labeled
    /// approximated spread; otherwise a range over them is *partial coverage*.
    pub prefix: &'a [Bar],
    /// The throttled snapshot of the forming bar's ladder, if any.
    pub partial_ladder: Option<&'a BarFootprint>,
    /// Bumped whenever the snapshot above is re-taken.
    pub partial_version: u64,
    /// The footprint layer's capability block: a feed with no traded volume
    /// has no honest profile to offer.
    pub blocked: bool,
    /// Whether the feed infers aggressor sides, so the delta is labeled.
    pub side_inferred: bool,
    /// The oldest global slot the L2 heatmap covers this frame, `None` when
    /// off or empty. Presentation only (the fill→outline cut), outside the
    /// computation key, so a growing map never re-merges.
    pub heat_first_slot: Option<usize>,
    /// The hovered bar that completes a one-anchor draft's range.
    pub draft_hover_bar: Option<f32>,
    /// The slot of a bar covering only part of its interval (the tape's first
    /// bar, see the pane's `partial_bucket_slot`). A range reaching it is short
    /// by what traded before the app connected, and says so.
    pub partial_bucket_slot: Option<usize>,
}

/// Bring every fixed-range-profile drawing's cached profile up to date;
/// returns whether a fold is still in flight (ask for another frame). Mutates
/// only derived state ([`RangeProfile`]), so it is never an undo step.
pub fn refresh(drawings: &mut Drawings<DrawingTool>, inputs: &RefreshInputs<'_>) -> bool {
    let core = ProfileInputs {
        closed: inputs.state.bars(),
        ladders: inputs.state.bar_footprints(),
        prefix: inputs.prefix,
        partial_ladder: inputs.partial_ladder,
        group: inputs.state.footprint_group(),
        series_revision: inputs.state.series_revision(),
        partial_version: inputs.partial_version,
        blocked: inputs.blocked,
        side_inferred: inputs.side_inferred,
        partial_bucket_slot: inputs.partial_bucket_slot,
        budget: inputs.budget,
    };
    let mut folding = false;
    for drawing in drawings.shown_mut() {
        if drawing.tool.id() != TOOL_ID || drawing.points.len() < 2 {
            continue;
        }
        let (a, b) = (drawing.points[0].bar, drawing.points[1].bar);
        let Some(payload) = drawing.payload.as_any_mut().downcast_mut::<FrvpPayload>() else {
            continue;
        };
        payload.heat_first_slot = inputs.heat_first_slot;
        folding |= RangeProfile::refresh(
            &mut payload.cache,
            ProfileRequest {
                min_bar: a.min(b),
                max_bar: a.max(b),
                extend_right: payload.extend_right,
                approximate_history: payload.approximate_history,
                value_area_pct: payload.value_area_pct,
            },
            &core,
        );
    }
    // The draft folds too, the hovered bar standing in for its second anchor.
    if let Some(draft) = drawings
        .draft_mut()
        .filter(|draft| draft.tool.id() == TOOL_ID)
    {
        let span = match (draft.points.first(), draft.points.get(1)) {
            (Some(a), Some(b)) => Some((a.bar, b.bar)),
            (Some(a), None) => inputs.draft_hover_bar.map(|hover| (a.bar, hover)),
            _ => None,
        };
        if let Some((a, b)) = span
            && let Some(payload) = draft.payload.as_any_mut().downcast_mut::<FrvpPayload>()
        {
            payload.heat_first_slot = inputs.heat_first_slot;
            folding |= RangeProfile::refresh(
                &mut payload.cache,
                ProfileRequest {
                    min_bar: a.min(b),
                    max_bar: a.max(b),
                    extend_right: payload.extend_right,
                    approximate_history: payload.approximate_history,
                    value_area_pct: payload.value_area_pct,
                },
                &core,
            );
        }
    }
    folding
}

#[cfg(test)]
#[path = "frvp_tests.rs"]
mod frvp_tests;
