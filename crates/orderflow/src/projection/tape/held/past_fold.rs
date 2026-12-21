//! A held tape continued from its last fold, the way the live tape continues
//! its seal (`tape_reuse.rs`): the cells of the windows the last fold covered
//! and no print since reached are copied, and only the rest of the blocks is
//! folded — the prints at the live edge, the block a pan exposes.
//!
//! Contract: a continued held tape equals a fold from scratch, cell for cell
//! and mark for mark. A native cell reads only the prints of its own window
//! that the fold's walk reaches, their coverage, the eviction horizon and the
//! fold's settings, so copying it is exact while none of those moved for its
//! window; its mark is copied
//! only on the same placement, else every cell is placed again. The book
//! beside the tape goes on from its own last read (`past_book.rs`).
//!
//! A fold bounded to pieces ([`crate::projection::FoldStep`]) covers only the windows
//! it reached, [`FoldRead::folded`]; the next one copies those and folds on,
//! so a tape folded piece by piece equals one folded at once. The last whole
//! tape is a second source: a pan that leaves its blocks copies what they
//! share and folds only the stretch they never held.

use std::sync::{Arc, Weak};

use crate::LiquidityHistory;
use crate::history::CoverageSegment;
use crate::projection::dots::window_start;
use crate::projection::tape_reuse::clipped;
use crate::projection::tiers::TapeExecutionGeometry;
use crate::projection::{HeatmapProjection, PastTape, TapeKey, VolumeDots};
use crate::rebuild_cause::{TapeFold, TapeRefold};

/// What a held tape's marks were folded from, kept beside it so the next fold
/// of the held tape folds only what changed.
#[derive(Debug, Clone)]
pub(crate) struct PastFold {
    /// The fold this describes; weak, so a dropped tape keeps nothing alive
    /// and no later fold can take its address.
    of: Weak<HeatmapProjection>,
    read: FoldRead,
}

/// A held tape folded again, and what the fold did.
#[derive(Debug)]
pub(crate) struct HeldFold {
    pub(crate) fold: PastFold,
    pub(crate) outcome: TapeFold,
}

/// What one fold of a held tape read.
#[derive(Debug, Clone)]
pub(in crate::projection) struct FoldRead {
    pub(in crate::projection) key: TapeKey,
    /// Prints recorded when it was folded.
    pub(in crate::projection) recorded: u64,
    /// Where its walk of the tape stopped
    /// ([`LiquidityHistory::aggressions_between`]).
    pub(in crate::projection) reach_ms: i64,
    /// The coverage its prints were keyed on.
    pub(in crate::projection) coverage: Vec<CoverageSegment>,
    /// The geometry its marks were placed on.
    pub(in crate::projection) placement: Option<TapeExecutionGeometry>,
    /// The windows its cells cover, `[from, until)`: the blocks, or what a
    /// fold bounded to pieces reached so far ([`crate::projection::FoldStep`]).
    pub(in crate::projection) folded: (i64, i64),
}

impl PastFold {
    /// The windows its tape's cells cover ([`FoldRead::folded`]).
    pub(in crate::projection) fn folded(&self) -> (i64, i64) {
        self.read.folded
    }
}

impl FoldRead {
    /// This read, as the description of `projection`, the fold it made.
    pub(in crate::projection) fn of(self, projection: &Arc<HeatmapProjection>) -> PastFold {
        PastFold {
            of: Arc::downgrade(projection),
            read: self,
        }
    }
}

/// The windows `[from_ms, until_ms)` a fold copies from `tape`, its last one,
/// and whether its marks may be copied too.
pub(in crate::projection) struct Kept<'a> {
    pub(in crate::projection) from_ms: i64,
    pub(in crate::projection) until_ms: i64,
    pub(in crate::projection) tape: &'a PastTape,
    pub(in crate::projection) placement: Option<&'a TapeExecutionGeometry>,
}

/// What a fold of the blocks `[from_ms, until_ms)`, walking the tape as far
/// as `reach_ms`, may copy from `previous`, the held tape and what it was
/// folded from; otherwise why every block is folded again.
pub(in crate::projection) fn kept<'a>(
    previous: Option<(&'a PastTape, &'a PastFold)>,
    history: &LiquidityHistory,
    dots: &VolumeDots,
    coverage: &[CoverageSegment],
    (from_ms, until_ms, reach_ms): (i64, i64, i64),
) -> Result<Kept<'a>, TapeRefold> {
    let (tape, PastFold { of, read: fold }) = previous.ok_or(TapeRefold::Unsealed)?;
    let facts = tape.projection.tape_facts.as_deref();
    let Some(facts) = facts.filter(|_| of.as_ptr() == Arc::as_ptr(&tape.projection)) else {
        return Err(TapeRefold::Unsealed);
    };
    let config = history.config();
    if let Some(cause) = fold.key.refold(config, dots.tape_window_ms) {
        return Err(cause);
    }
    refold_if(tape.rungs.1 != dots.tape_level_ticks, TapeRefold::Level)?;
    let lo = from_ms.max(tape.from_ms).max(fold.folded.0);
    let overlap_until = until_ms.min(tape.until_ms).min(fold.folded.1);
    refold_if(overlap_until <= lo, TapeRefold::Moved)?;
    let recorded = history.counters().aggressions_recorded;
    let retained = history.aggression_count();
    let fresh = (recorded.checked_sub(fold.recorded))
        .and_then(|fresh| usize::try_from(fresh).ok())
        .filter(|fresh| *fresh <= retained)
        .ok_or(TapeRefold::HistoryCut)?;
    // A print recorded since lands in its own window, and so does one only
    // this walk or only the last one reached: copy only the windows before
    // the first one such a print is in.
    let walks = (fold.reach_ms.min(reach_ms), fold.reach_ms.max(reach_ms));
    let reached_by_one = (walks.0 < walks.1)
        .then(|| history.aggressions_between(walks.0, Some(walks.1)))
        .into_iter()
        .flatten();
    let hi = history
        .aggressions()
        .skip(retained - fresh)
        .chain(reached_by_one)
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
        !clipped(coverage, (lo, hi)).eq(clipped(&fold.coverage, (lo, hi))),
        TapeRefold::Coverage,
    )?;
    Ok(Kept {
        from_ms: lo,
        until_ms: hi,
        tape,
        placement: fold.placement.as_ref(),
    })
}

/// The better of two copies: the one that copies more windows, else the
/// first one's refusal.
pub(in crate::projection) fn wider<'a>(
    first: Result<Kept<'a>, TapeRefold>,
    second: Result<Kept<'a>, TapeRefold>,
) -> Result<Kept<'a>, TapeRefold> {
    match (first, second) {
        (Ok(first), Ok(second))
            if second.until_ms - second.from_ms > first.until_ms - first.from_ms =>
        {
            Ok(second)
        }
        (Err(_), Ok(second)) => Ok(second),
        (first, _) => first,
    }
}

/// What a fold that copied `kept`, or could not, did with the held tape.
pub(in crate::projection) fn outcome(kept: &Result<Kept<'_>, TapeRefold>) -> TapeFold {
    kept.as_ref()
        .map_or_else(|cause| TapeFold::Refolded(*cause), |_| TapeFold::Continued)
}

fn refold_if(refolds: bool, cause: TapeRefold) -> Result<(), TapeRefold> {
    if refolds { Err(cause) } else { Ok(()) }
}
