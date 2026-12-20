//! The live half of a frame, continuing the last publication's sealed tape.
use super::BookEngine;
use crate::projection::{
    SealInputs, TapeKey, project_bbo_paths, project_live_folded, seal_from_ms, seal_tape,
};
use crate::rebuild_cause::{Invalidation, TapeFold};
use crate::{BarTimeline, HeatmapProjection, PriceWindow, SettledProjection, VolumeDots};
use std::sync::Arc;

impl BookEngine {
    pub(super) fn invalidate_projection(&mut self, cause: Invalidation) {
        self.settled_cache.half = None;
        self.rebuilds.note_invalidation(cause);
        match (cause, self.history.latest_book_ms()) {
            // Every setting a block reads is in its epoch, compared by value.
            (Invalidation::Config(_), _) => {}
            // Marked at the book's newest instant, after every sealed bar.
            (Invalidation::Gap | Invalidation::DeltaRejected, Some(at_ms)) => {
                self.settled_cache.blocks.drop_from(at_ms);
            }
            // The book itself was replaced, reset or restarted.
            (
                Invalidation::Gap
                | Invalidation::DeltaRejected
                | Invalidation::Grouping
                | Invalidation::Capture
                | Invalidation::Restart
                | Invalidation::Snapshot,
                _,
            ) => self.settled_cache.blocks.clear(),
        }
        // Keep historical ink during a soft rebuild, but a lost generation
        // cannot continue advertising an exact current-book preview.
        if let Some(frame) = &mut self.last_frame
            && frame.projection.cells.iter().any(|cell| cell.current_book)
        {
            let frame = Arc::make_mut(frame);
            let projection = Arc::make_mut(&mut frame.projection);
            Arc::make_mut(&mut projection.cells).retain(|cell| !cell.current_book);
            projection.current_book = None;
        }
    }

    /// Build the moving half on `settled`, folding only the native tape after
    /// the last publication's seal, and seal the result for the next frame
    /// and for the painter. Sealed short of the correlation reach
    /// ([`seal_from_ms`]): a reduction still on its way may match a print
    /// that recent.
    pub(super) fn project_live_half(
        &mut self,
        timeline: &BarTimeline,
        prices: PriceWindow,
        settled: &SettledProjection,
        dots: Option<&VolumeDots>,
    ) -> HeatmapProjection {
        let previous = self.last_frame.clone();
        let previous = previous
            .as_ref()
            .and_then(|frame| frame.projection.tape_facts.as_deref());
        // A sealed native tape is drawn from its cells: its marks are not built.
        let seal_from_ms = seal_from_ms(&self.history, timeline);
        let leave_tape_marks = seal_from_ms.is_some() && self.view.leaves_tape_marks();
        let (live, tape_fold) = project_live_folded(
            &self.history,
            timeline,
            prices,
            settled,
            dots,
            previous,
            &mut self.view.lane_fold,
            leave_tape_marks,
        );
        if let Some(fold) = tape_fold
            && self.rebuilds.note_tape(fold)
        {
            journal_tape_fold(&self.symbol, "live", fold);
        }
        // The count cap leaves the live half's prints, so the next pass can
        // continue this one (`reusable_through`); never more than a window
        // before the tape, so candles panned far back pin nothing.
        self.history.protect_prints_from(
            settled
                .live_from_ms
                .zip(timeline.lane_bounds_ms())
                .filter(|_| self.view.tape_end_ms.is_none())
                .map(|(live_from_ms, (start_ms, end_ms))| {
                    live_from_ms.max(start_ms.saturating_sub(end_ms.saturating_sub(start_ms)))
                }),
        );
        let mut projection = settled.with_live(live, self.history.config());
        // A held tape draws its own lines on its own clock (`PastHeat`).
        if self.view.tape_end_ms.is_none() {
            projection.bbo_lines = Arc::new(project_bbo_paths(&self.history, timeline, prices));
        }
        if let (Some(facts), Some(dots)) =
            (projection.tape_facts.as_mut().and_then(Arc::get_mut), dots)
        {
            let inputs = SealInputs {
                key: TapeKey::of(self.history.config(), dots.tape_window_ms),
                seal_from_ms,
                lane_from_ms: timeline.lane_start_ms(),
                recorded: self.history.counters().aggressions_recorded,
            };
            seal_tape(facts, previous, inputs);
        }
        projection
    }
}

/// Journal a fold that did something else with the native tape than the
/// fold before: continued its seal or last fold, or folded it again and why.
/// `tape` is `live`, `held` for a tape held in the past, or `held_book` for
/// a read of that tape's book.
pub(super) fn journal_tape_fold(symbol: &str, tape: &str, fold: TapeFold) {
    let (outcome, cause) = match fold {
        TapeFold::Continued => ("continued", None),
        TapeFold::Refolded(cause) => ("refolded", Some(cause)),
    };
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "HEATMAP_TAPE_FOLD_CHANGED",
        symbol,
        tape,
        outcome,
        cause = cause.map(tracing::field::display),
        action = "observe",
        "order-flow native tape fold changed"
    );
}

/// Journal a held tape's fold in pieces starting, with the pieces it has
/// left, or ending at zero: whole and drawn, or dropped with its hold. The
/// passes between are counted (`held_fold_pending_pieces`), never journalled.
pub(super) fn journal_held_pieces(symbol: &str, pending_pieces: usize, dropped: bool) {
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "HEATMAP_TAPE_FOLD_CHANGED",
        symbol,
        tape = "held",
        outcome = match (pending_pieces > 0, dropped) {
            (true, _) => "folding",
            (false, false) => "folded",
            (false, true) => "dropped",
        },
        pending_pieces,
        action = "observe",
        "order-flow held tape fold in pieces changed"
    );
}
