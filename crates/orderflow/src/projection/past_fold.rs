//! A held tape continued from its last fold, the way the live tape continues
//! its seal (`tape_reuse.rs`): the cells of the windows the last fold covered
//! and no print since reached are copied, and only the rest of the blocks is
//! folded — the prints at the live edge, the block a pan exposes.
//!
//! Contract: a continued held tape equals a fold from scratch, cell for cell
//! and mark for mark. A native cell reads only the prints of its own window,
//! their coverage, the eviction horizon and the fold's settings, so copying
//! it is exact while none of those moved for its window; its mark is copied
//! only on the same placement, else every cell is placed again. The book
//! beside the tape is not continued: every fold reads it again.

use std::sync::{Arc, Weak};

use super::dots::window_start;
use super::tape_reuse::clipped;
use super::tiers::TapeExecutionGeometry;
use super::{HeatmapProjection, PastTape, TapeKey, VolumeDots};
use crate::history::{CoverageSegment, LiquidityHistory};
use crate::rebuild_cause::{TapeFold, TapeRefold};

/// What a held tape's marks were folded from, kept beside it so the next fold
/// of the held tape folds only what changed.
#[derive(Debug, Clone)]
pub(crate) struct PastFold {
    /// The fold this describes; weak, so a dropped tape keeps nothing alive
    /// and no later fold can take its address.
    of: Weak<HeatmapProjection>,
    key: TapeKey,
    /// Prints recorded when it was folded.
    recorded: u64,
    /// The coverage its prints were keyed on.
    coverage: Vec<CoverageSegment>,
    /// The geometry its marks were placed on.
    placement: Option<TapeExecutionGeometry>,
}

/// A held tape folded again, and what the fold did.
#[derive(Debug)]
pub(crate) struct HeldFold {
    pub(crate) fold: PastFold,
    pub(crate) outcome: TapeFold,
}

/// What one fold of a held tape read, to describe it once it is shared.
pub(super) struct FoldRead {
    pub(super) key: TapeKey,
    pub(super) recorded: u64,
    pub(super) coverage: Vec<CoverageSegment>,
    pub(super) placement: Option<TapeExecutionGeometry>,
}

impl FoldRead {
    pub(super) fn of(self, projection: &Arc<HeatmapProjection>) -> PastFold {
        PastFold {
            of: Arc::downgrade(projection),
            key: self.key,
            recorded: self.recorded,
            coverage: self.coverage,
            placement: self.placement,
        }
    }
}

/// The windows `[from_ms, until_ms)` a fold copies from `tape`, its last one,
/// and whether its marks may be copied too.
pub(super) struct Kept<'a> {
    pub(super) from_ms: i64,
    pub(super) until_ms: i64,
    pub(super) tape: &'a PastTape,
    pub(super) placement: Option<&'a TapeExecutionGeometry>,
}

/// What a fold of the blocks `[from_ms, until_ms)` may copy from `previous`,
/// the held tape and what it was folded from; otherwise why every block is
/// folded again.
pub(super) fn kept<'a>(
    previous: Option<(&'a PastTape, &'a PastFold)>,
    history: &LiquidityHistory,
    dots: &VolumeDots,
    coverage: &[CoverageSegment],
    (from_ms, until_ms): (i64, i64),
) -> Result<Kept<'a>, TapeRefold> {
    let (tape, fold) = previous.ok_or(TapeRefold::Unsealed)?;
    let facts = tape.projection.tape_facts.as_deref();
    let Some(facts) = facts.filter(|_| fold.of.as_ptr() == Arc::as_ptr(&tape.projection)) else {
        return Err(TapeRefold::Unsealed);
    };
    let config = history.config();
    if let Some(cause) = fold.key.refold(config, dots.tape_window_ms) {
        return Err(cause);
    }
    refold_if(tape.rungs.1 != dots.tape_level_ticks, TapeRefold::Level)?;
    let lo = from_ms.max(tape.from_ms);
    let overlap_until = until_ms.min(tape.until_ms);
    refold_if(overlap_until <= lo, TapeRefold::Moved)?;
    let recorded = history.counters().aggressions_recorded;
    let retained = history.aggression_count();
    let fresh = (recorded.checked_sub(fold.recorded))
        .and_then(|fresh| usize::try_from(fresh).ok())
        .filter(|fresh| *fresh <= retained)
        .ok_or(TapeRefold::HistoryCut)?;
    // A print recorded since lands in its own window: copy only the windows
    // before the first one a new print reached.
    let hi = history
        .aggressions()
        .skip(retained - fresh)
        .map(|print| print.timestamp_ms)
        .filter(|timestamp_ms| *timestamp_ms >= lo)
        .map(|timestamp_ms| window_start(timestamp_ms, dots.tape_window_ms))
        .fold(overlap_until, i64::min);
    refold_if(hi <= lo, TapeRefold::LatePrint)?;
    // Eviction may advance behind the copied windows, never into them.
    let (was, now) = (facts.evicted_through_ms, history.evicted_through_ms());
    refold_if(
        was != now && !now.is_some_and(|now| now < lo && was.is_none_or(|was| now >= was)),
        TapeRefold::HistoryCut,
    )?;
    refold_if(
        !clipped(coverage, hi).eq(clipped(&fold.coverage, hi)),
        TapeRefold::Coverage,
    )?;
    Ok(Kept {
        from_ms: lo,
        until_ms: hi,
        tape,
        placement: fold.placement.as_ref(),
    })
}

/// What a fold that copied `kept`, or could not, did with the held tape.
pub(super) fn outcome(kept: &Result<Kept<'_>, TapeRefold>) -> TapeFold {
    kept.as_ref()
        .map_or_else(|cause| TapeFold::Refolded(*cause), |_| TapeFold::Continued)
}

fn refold_if(refolds: bool, cause: TapeRefold) -> Result<(), TapeRefold> {
    if refolds { Err(cause) } else { Ok(()) }
}
