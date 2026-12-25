//! The native tape held at a past instant, read from the sealed chunks the
//! live tape shares with it.
use std::sync::Arc;
use std::time::Duration;

use rust_decimal::Decimal;

use super::project::Stopwatch;
use super::{BookEngine, ProjectionRequest, typical_bar_ms};
use crate::LiquidityHistory;
use crate::duty_cycle::DutyStage;
use crate::grouping::EffectiveGrouping;
use crate::projection::{
    BubbleChunks, FoldPass, HELD_FOLD_PIECES_PER_PASS, LaneFold, PastBars, PastHeat, PastTape,
    PriceWindow, SettledProjection, VolumeDots, read_book, read_past_tape,
};
use crate::rebuild_cause::TapeFold;

/// What the view last asked of the engine beside its frame.
#[derive(Debug, Default)]
pub(super) struct ViewAsk {
    /// The newest request's price window; `None` until the first request or
    /// after a symbol reset, when the ladder falls back to each side's best.
    pub(super) price_window: Option<(Decimal, Decimal)>,
    /// Where the native tape's right edge is held; `None` follows live.
    pub(super) tape_end_ms: Option<i64>,
    /// The native tape at `tape_end_ms`.
    pub(super) held: Option<HeldTape>,
    /// What the lane of the view's requests keeps between them: an averaged
    /// lane's fold, and the book's sealed chunks, which a held tape reads too.
    pub(super) lane_fold: LaneFold,
    /// The tape's sealed cells, which the live pass fills and a held tape
    /// reads.
    pub(super) bubbles: BubbleChunks,
    /// Engine tests keep a sealed native tape's marks unless they ask
    /// otherwise, so their complete-path oracle can read them.
    #[cfg(test)]
    pub(super) leaves_tape_marks: bool,
    /// Engine tests fold a held tape a few chunks a pass, as the worker does,
    /// unless they ask for all at once, the oracle a resumed fold equals.
    #[cfg(test)]
    pub(super) folds_whole: bool,
    /// A shadow engine reads its held book as wide as its original did after
    /// a colour switch ([`BookEngine::with_beside`]).
    #[cfg(test)]
    pub(super) reads_beside: bool,
}

/// The held tape published.
#[derive(Debug)]
pub(super) struct HeldTape {
    /// The newest read: read again only when its blocks or what they were
    /// read from change ([`PastTape::reused_at`]), or while chunks are left.
    tape: Arc<PastTape>,
    /// The history's epoch it was read in: a tape frozen in another one,
    /// as of a symbol's book before a reset, is never reused.
    epoch: u64,
    /// What its last pass folded, and the chunks left.
    pass: FoldPass,
    /// Its fold was stopped by a request that drew no held tape: the next
    /// request that draws one goes on, though the worker does not come back
    /// for it alone.
    stopped: bool,
}

/// Reads a held tape's book over blocks, a lead, a window and a grouping.
type ReadBook<'a> = &'a mut dyn FnMut(
    &LiquidityHistory,
    (i64, i64),
    (i64, bool),
    i64,
    EffectiveGrouping,
) -> PastHeat;

/// A held tape read: the tape, what its cells were folded from when it was
/// not reused, and what the pass did.
type Drawn = (Arc<PastTape>, Option<TapeFold>, FoldPass);

impl HeldTape {
    /// The tape the pane draws, partial while it folds.
    pub(super) fn shown(&self) -> &Arc<PastTape> {
        &self.tape
    }

    /// Whether its fold stopped short, with chunks left to fold.
    pub(super) fn folding(&self) -> bool {
        self.pass.pending > 0 && !self.stopped
    }

    /// Whether it is not whole yet: folding, or stopped before it was whole.
    pub(super) fn unfinished(&self) -> bool {
        self.pass.pending > 0 || self.stopped
    }
}

impl ViewAsk {
    /// Whether a sealed native tape's marks are left to its cells: the
    /// painter draws its dots from them, and no other reader needs a mark.
    pub(super) fn leaves_tape_marks(&self) -> bool {
        #[cfg(test)]
        return self.leaves_tape_marks;
        #[cfg(not(test))]
        true
    }

    /// Chunks of a held tape one pass folds at most.
    fn held_fold_pieces(&self) -> usize {
        #[cfg(test)]
        if self.folds_whole {
            return usize::MAX;
        }
        HELD_FOLD_PIECES_PER_PASS
    }
}

impl BookEngine {
    /// Hold the native tape's right edge at `end_ms`, or follow live again
    /// with `None`. Nothing here reads a clock, and the live frame never depends on it.
    pub fn set_tape_end(&mut self, end_ms: Option<i64>) {
        self.view.tape_end_ms = end_ms;
        if end_ms.is_none() {
            self.release_held();
        }
    }

    /// Keep the tape's sealed book the last frame drew, and none before it.
    pub fn forget_past_tiles(&mut self) {
        self.view.lane_fold.tiles.keep_last_read();
    }

    /// Let the held tape go with its hold, journalling a fold in pieces it abandons.
    pub(super) fn release_held(&mut self) {
        self.view.held = None;
        self.rebuilds.held_shown_end_ms = None;
        self.note_held_pass(FoldPass::default(), true);
    }

    /// Stop the held tape's fold in pieces, keeping the tape it publishes:
    /// a drop.
    pub(super) fn stop_held_fold(&mut self) {
        if let Some(held) = &mut self.view.held {
            held.stopped = true;
            self.note_held_dropped();
        }
    }

    /// Count a dropped fold, journalling a fold in pieces it abandons; the
    /// tape still published stays.
    fn note_held_dropped(&mut self) {
        let shown = self.view.held.as_ref().map(HeldTape::shown);
        self.rebuilds
            .note_held_dropped(shown.map(|tape| tape.end_ms));
        self.note_held_pass(FoldPass::default(), true);
    }

    /// Count a pass of the held tape's fold, journalling a fold in pieces
    /// only where it starts and where it ends: whole, or `dropped`.
    fn note_held_pass(&mut self, pass: FoldPass, dropped: bool) {
        if self.rebuilds.note_held_pass(pass.folded, pass.pending) {
            super::live_tape::journal_held_pieces(&self.symbol, pass.pending, dropped);
        }
    }

    /// Whether the held tape is still being folded piece by piece: the
    /// worker must come back for the rest even if nothing else arrives.
    #[must_use]
    pub fn held_fold_pending(&self) -> bool {
        self.view.held.as_ref().is_some_and(HeldTape::folding)
    }

    /// Draw the held tape for this request beside its frame, counting what
    /// its fold did, what it cost on `clock`, and journalling a change.
    /// Its cells name no axis; its book is
    /// read on `rows`, the price rows the settled half was built over, and
    /// the painter's price shift moves it onto the axis, so a vertical drag
    /// inside the rows reads no book.
    pub(super) fn draw_past(
        &mut self,
        request: &ProjectionRequest,
        (settled, rows): (&SettledProjection, PriceWindow),
        dots: Option<&VolumeDots>,
        (held, refolds_the_same): (Option<HeldTape>, bool),
        clock: &mut Stopwatch<'_>,
    ) {
        let started = clock.start();
        let epoch = self.history.epoch();
        // A tape from another epoch, or not whole yet, is read again.
        let reusable =
            (held.as_ref()).is_some_and(|held| held.epoch == epoch && !held.unfinished());
        let folding = held.as_ref().is_some_and(HeldTape::folding);
        let mut bubbles = std::mem::take(&mut self.view.bubbles);
        let mut lane = std::mem::take(&mut self.view.lane_fold);
        let mut read = Duration::ZERO;
        let drawn = PriceWindow::from_f64_range(request.price_range).and_then(|_| {
            let previous = held.as_ref().map(|held| &held.tape);
            let mut book = |history: &_, blocks, lead, window_ms, grouping| {
                let started = clock.start();
                let on = (rows, grouping);
                let heat = read_book(history, &mut lane.tiles, blocks, lead, window_ms, on);
                read = clock.since(started);
                heat
            };
            let reuse = (refolds_the_same, reusable);
            let ask = (request, settled, dots, rows);
            self.read_past(ask, previous, reuse, &mut bubbles, &mut book)
        });
        self.rebuilds.note_tape_tiles(lane.tiles.built());
        self.view.lane_fold = lane;
        self.view.bubbles = bubbles;
        if !read.is_zero() {
            self.rebuilds.held_book_read_us = u64::try_from(read.as_micros()).unwrap_or(u64::MAX);
        }
        let spent = clock.since(started);
        let cost_us = u64::try_from(spent.as_micros()).unwrap_or(u64::MAX);
        let Some((tape, folded, pass)) = drawn else {
            // The tape drawn stays published until another replaces it, but
            // never on other price rows than the frame's.
            if let Some(mut held) = held {
                let stopped = std::mem::replace(&mut held.stopped, true);
                let same_rows = held.tape.heat.effective_grouping == settled.effective_grouping;
                self.view.held = same_rows.then_some(held);
                if !stopped {
                    self.note_held_dropped();
                }
            }
            return;
        };
        if let Some(outcome) = folded {
            if let Some(ended) = clock.start() {
                let duty = &mut self.rebuilds.duty;
                duty.busy(DutyStage::HeldBook, ended, read);
                duty.busy(DutyStage::HeldTape, ended, spent.saturating_sub(read));
            }
            // A fold going on journals only its start and end.
            if self.rebuilds.note_held_tape(outcome, cost_us) && !folding {
                super::live_tape::journal_tape_fold(&self.symbol, "held", outcome);
            }
        }
        self.note_held_pass(pass, false);
        self.rebuilds.held_shown_end_ms = Some(tape.end_ms);
        self.view.held = Some(HeldTape {
            tape,
            epoch,
            pass,
            stopped: false,
        });
    }

    /// The past tape for this request, beside — never inside — its frame.
    /// `held` is the tape published so far; `refolds_the_same` when it was
    /// read from this request, settings and history, so only the held end
    /// can differ; `reusable` when it is whole and of the history's epoch.
    fn read_past(
        &self,
        (request, settled, dots, rows): (
            &ProjectionRequest,
            &SettledProjection,
            Option<&VolumeDots>,
            PriceWindow,
        ),
        held: Option<&Arc<PastTape>>,
        (refolds_the_same, reusable): (bool, bool),
        bubbles: &mut BubbleChunks,
        book: ReadBook<'_>,
    ) -> Option<Drawn> {
        let end_ms = self
            .view
            .tape_end_ms
            .filter(|_| request.lane && self.config.native_tape())?;
        // The book beside a held tape is read with volume dots or without.
        let dots = dots.filter(|dots| dots.native_tape);
        let reference_ms = typical_bar_ms(request);
        let window_ms = self.config.lane_window_ms(reference_ms).max(1);
        let latest_end = end_ms.min(self.history.latest_ms()?);
        let retained = self.history.tape_retained_from_ms();
        // The held book fills the tape's insets as the live one does: read
        // as far beyond each side of the window as the view's pixels ask.
        let lead_ms = request
            .dot_zoom
            .as_ref()
            .map_or(0, |zoom| zoom.tape_lead_ms(window_ms));
        let lead = (lead_ms, request.tape_lead_capped());
        let grouping = settled.effective_grouping;
        if let Some(reused) = held.filter(|_| reusable).and_then(|held| {
            held.reused_at(
                (latest_end, window_ms),
                dots,
                retained,
                (&self.history, rows, grouping, lead),
                refolds_the_same,
            )
        }) {
            return Some((reused, None, FoldPass::default()));
        }
        let (mut tape, outcome, pass) = read_past_tape(
            &self.history,
            PastBars {
                first_bar_index: request.first_bar_index,
                closed: &request.closed,
                partial: request.partial.as_ref(),
            },
            (end_ms, window_ms, reference_ms),
            rows,
            settled,
            dots,
            lead,
            (bubbles, self.view.held_fold_pieces()),
            |blocks| {
                let recoloured = held.is_some_and(|held| {
                    held.heat.heat_profile != Some(self.config.heat_profile)
                        || (held.reads_beside() && held.from_ms == blocks.0)
                });
                #[cfg(test)]
                let recoloured = recoloured || self.view.reads_beside;
                let blocks = if recoloured {
                    self.with_beside(blocks, lead.0)
                } else {
                    blocks
                };
                let heat = book(&self.history, blocks, lead, window_ms, grouping);
                // The same bands keep their address, so nothing downstream
                // places them again.
                let same = held.filter(|held| *held.heat == heat);
                same.map_or_else(|| Arc::new(heat), |held| Arc::clone(&held.heat))
            },
        )?;
        if let Some(held) = held.filter(|held| held.projection == tape.projection) {
            tape.projection = Arc::clone(&held.projection);
        }
        Some((Arc::new(tape), outcome, pass))
    }

    /// `blocks` and one read of them a side, no further than the newest
    /// book: all a held tape may still draw of other reads. Every read in
    /// other colours covers it whole until the tape leaves its blocks, as the
    /// pane may miss any one of them: bands in the colours it replaces
    /// never stand beside its own, and a drag right after a switch would show
    /// its edges carried where a book was already read.
    fn with_beside(&self, (from_ms, until_ms): (i64, i64), lead_ms: i64) -> (i64, i64) {
        let span = (until_ms - from_ms).saturating_add(2 * lead_ms.max(0));
        // The read adds the lead: reaching past the newest book, it would be
        // read again at every update.
        let newest = (self.history.latest_book_ms()).map_or(until_ms, |newest| newest - lead_ms);
        (
            from_ms.saturating_sub(span),
            until_ms.max(newest.min(until_ms.saturating_add(span))),
        )
    }
}
