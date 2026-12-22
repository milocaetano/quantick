//! The native tape held at a past instant, rebuilt with the projection that
//! moves it.
use std::sync::Arc;
use std::time::Duration;

use rust_decimal::Decimal;

use super::project::Stopwatch;
use super::{BookEngine, ProjectionRequest, typical_bar_ms};
use crate::duty_cycle::DutyStage;
use crate::projection::{
    BookRead, FoldPass, FoldStep, HELD_FOLD_PIECES_PER_PASS, HeldBook, HeldFold, PastBars,
    PastBook, PastFold, PastHeat, PastTape, PriceWindow, SettledProjection, VolumeDots,
    continue_past_tape, read_near_end,
};

/// What the view last asked of the engine beside its frame.
#[derive(Debug, Default)]
pub(super) struct ViewAsk {
    /// The newest request's price window; `None` until the first request or
    /// after a symbol reset, when the ladder falls back to each side's best.
    pub(super) price_window: Option<(Decimal, Decimal)>,
    /// Where the native tape's right edge is held; `None` follows live.
    pub(super) tape_end_ms: Option<i64>,
    /// The native tape at `tape_end_ms`, with what it was folded and read
    /// from: dropped as one.
    pub(super) held: Option<HeldTape>,
    /// The averaged lane of the view's requests, folded once per closed run.
    pub(super) lane_fold: crate::projection::LaneFold,
    /// Engine tests keep a sealed native tape's marks unless they ask
    /// otherwise, so their complete-path oracle can read them.
    #[cfg(test)]
    pub(super) leaves_tape_marks: bool,
    /// Engine tests fold a held tape in pieces, as the worker does, unless
    /// they ask for the whole span at once, the oracle a resumed fold equals.
    #[cfg(test)]
    pub(super) folds_whole: bool,
    /// The price rows a shadow engine opens on: those its original held.
    #[cfg(test)]
    pub(super) rows: Option<super::price_rows::PriceRows>,
}

/// The held tape and what the next fold and read go on from. Its fold and
/// book describe its tape only: a tape no longer held takes them with it.
#[derive(Debug)]
pub(super) struct HeldTape {
    /// The newest fold: folded again only when its blocks or what they were
    /// folded from change ([`PastTape::reused_at`]), or still being folded
    /// piece by piece ([`FoldStep`]).
    tape: Arc<PastTape>,
    /// The history's epoch it was folded in: a tape frozen in another one,
    /// as of a symbol's book before a reset, is never reused.
    epoch: u64,
    /// What its marks were folded from (`projection/tape/held/past_fold.rs`).
    fold: Option<PastFold>,
    /// What its book was read from (`projection/tape/held/past_book.rs`).
    book: Option<PastBook>,
    /// Where its fold stopped, and the pieces left.
    pass: FoldPass,
    /// The newest whole tape: `tape` once whole, else the tape before it
    /// while `tape` folds, or none on a first hold. Beside it, what its
    /// marks were folded from: a fold that left its blocks copies what they
    /// share ([`FoldStep::whole`]).
    shown: Option<(Arc<PastTape>, Option<PastFold>)>,
    /// While `tape` folds and `shown` does not reach its right edge, the
    /// one published instead: its marks so far, folded nearest the edge
    /// first, beside the book nearest the edge ([`read_near_end`]). What
    /// neither reached yet the pane marks as book still loading, never as
    /// an empty book.
    partial: Option<Arc<PastTape>>,
    /// Its fold was stopped by a request that drew no held tape
    /// ([`HeldTape::kept`]): the next request that draws one folds again.
    stopped: bool,
}

/// The held tape so far, what its marks were folded from, where its fold
/// stopped, the last whole tape with its fold, and the book nearest the
/// edge the last pass read.
type HeldSoFar<'a> = (
    Option<Arc<PastTape>>,
    Option<&'a PastFold>,
    FoldPass,
    (
        Option<(&'a PastTape, &'a PastFold)>,
        Option<&'a PastTape>,
        Option<&'a Arc<PastHeat>>,
    ),
);

/// A held tape drawn: the tape, what its fold did, where it stopped, and
/// the tape published while it folds.
type Drawn = (
    Arc<PastTape>,
    Option<HeldFold>,
    FoldPass,
    Option<Arc<PastTape>>,
);

impl HeldTape {
    /// The tape the pane draws.
    pub(super) fn shown(&self) -> Option<&Arc<PastTape>> {
        self.partial
            .as_ref()
            .or_else(|| self.shown.as_ref().map(|(tape, _)| tape))
    }

    /// Whether its fold stopped short, with pieces left to fold.
    pub(super) fn folding(&self) -> bool {
        self.pass.pending > 0
    }

    /// Whether it is not whole yet: folding, or kept from a stopped fold,
    /// which the next request that draws a held tape folds again though the
    /// worker does not come back for it alone.
    pub(super) fn unfinished(&self) -> bool {
        self.folding() || self.stopped
    }

    /// A hold whose fold and book were dropped, keeping the tapes it
    /// published in `epoch`: the next pass folds again from the one drawn
    /// and the pane never goes blank meanwhile. A partial tape kept stays
    /// partial, so no pass reuses it as whole.
    fn kept(
        shown: Option<(Arc<PastTape>, Option<PastFold>)>,
        partial: Option<Arc<PastTape>>,
        epoch: u64,
    ) -> Option<Self> {
        let tape = partial.as_ref().or(shown.as_ref().map(|(tape, _)| tape))?;
        Some(Self {
            tape: Arc::clone(tape),
            epoch,
            fold: None,
            book: None,
            pass: FoldPass::default(),
            shown: shown.map(|(tape, _)| (tape, None)),
            partial,
            stopped: true,
        })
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

    /// Pieces of a held tape one pass folds at most.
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

    /// Let the held tape go with its hold, live again or drawn on other
    /// settings, journalling a fold in pieces it abandons.
    pub(super) fn release_held(&mut self) {
        self.view.held = None;
        self.rebuilds.held_shown_end_ms = None;
        self.note_held_pass(FoldPass::default(), true);
    }

    /// Stop the held tape's fold in pieces, keeping the tape it publishes
    /// ([`HeldTape::kept`]): a drop.
    pub(super) fn stop_held_fold(&mut self) {
        let kept = self.view.held.take().and_then(|held| {
            let epoch = held.epoch;
            HeldTape::kept(held.shown, held.partial, epoch)
        });
        self.drop_held(kept);
    }

    /// Drop the held tape's fold, journalling a fold in pieces it abandons
    /// and counting the drop apart from a whole fold; `kept`, the hold it
    /// still publishes ([`HeldTape::kept`]), stays.
    fn drop_held(&mut self, kept: Option<HeldTape>) {
        self.view.held = kept;
        let shown = self.view.held.as_ref().and_then(HeldTape::shown);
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
    /// The held tape's marks are folded on the visible axis; its book is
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
        let holding = held.is_some();
        let stopped = held.as_ref().is_some_and(|held| held.stopped);
        // A tape from another epoch is gone on from, never reused whole.
        let frozen = held.as_ref().is_some_and(|held| held.epoch == epoch);
        let (tape, fold, book, pass, shown, partial) = held.map_or_else(Default::default, |held| {
            // The book nearest the edge is read in this epoch only.
            let partial = held.partial.filter(|_| held.epoch == epoch);
            (
                Some(held.tape),
                held.fold,
                held.book,
                held.pass,
                held.shown,
                partial,
            )
        });
        // The last whole tape is a source of its own only while the newest
        // fold is partial: once whole, the newest is that tape.
        let whole = shown
            .as_ref()
            .filter(|_| pass.pending > 0)
            .and_then(|(tape, fold)| Some((&**tape, fold.as_ref()?)));
        let book = tape.as_ref().map(|tape| Arc::clone(&tape.heat)).zip(book);
        let mut tick = || clock.start();
        let mut reads = BookRead::new(book, &mut tick);
        let drawn = PriceWindow::from_f64_range(request.price_range).and_then(|visible| {
            let ask = (request, settled, dots, (visible, rows));
            let last = shown.as_ref().map(|(tape, _)| &**tape);
            let near = partial.as_ref().map(|partial| &partial.heat);
            let previous = (tape, fold.as_ref(), pass, (whole, last, near));
            self.project_past(ask, previous, (refolds_the_same, frozen), &mut reads)
        });
        let (book, read) = reads.finish();
        // A fold going on from a stopped one journals only its start and end.
        let resumed = pass.pending > 0;
        let book_us = read.as_ref().map_or(0, |read| read.cost_us);
        if let Some(HeldBook { outcome, cost_us }) = read
            && self.rebuilds.note_held_book(outcome, cost_us)
            && !resumed
        {
            super::live_tape::journal_tape_fold(&self.symbol, "held_book", outcome);
        }
        let spent = clock.since(started);
        let cost_us = u64::try_from(spent.as_micros()).unwrap_or(u64::MAX);
        let Some((tape, folded, next, partial)) = drawn else {
            // Only a tape folded in this epoch stays published.
            if holding {
                let kept = frozen.then(|| HeldTape::kept(shown, partial, epoch));
                if stopped {
                    // Stopped already: nothing more is dropped.
                    self.view.held = kept.flatten();
                } else {
                    self.drop_held(kept.flatten());
                }
            }
            return;
        };
        let fold = match folded {
            Some(HeldFold { fold, outcome }) => {
                if let Some(ended) = clock.start() {
                    let duty = &mut self.rebuilds.duty;
                    let book = Duration::from_micros(book_us);
                    duty.busy(DutyStage::HeldBook, ended, book);
                    duty.busy(DutyStage::HeldTape, ended, spent.saturating_sub(book));
                }
                if self.rebuilds.note_held_tape(outcome, cost_us) && !resumed {
                    super::live_tape::journal_tape_fold(&self.symbol, "held", outcome);
                }
                Some(fold)
            }
            None => fold,
        };
        self.note_held_pass(next, false);
        let shown = if next.pending == 0 {
            Some((Arc::clone(&tape), fold.clone()))
        } else {
            shown
        };
        self.view.held = Some(HeldTape {
            tape,
            epoch,
            fold,
            book,
            pass: next,
            shown,
            partial,
            stopped: false,
        });
        let shown = self.view.held.as_ref().and_then(HeldTape::shown);
        self.rebuilds.held_shown_end_ms = shown.map(|tape| tape.end_ms);
    }

    /// The past tape for this request, beside — never inside — its frame,
    /// and what its fold did when it folded. `held` is the tape held so far
    /// and what its marks were folded from; `refolds_the_same` when it was
    /// folded from this request, settings and history, so only the held end
    /// can differ; `reusable` when it was folded in the history's epoch.
    fn project_past(
        &self,
        (request, settled, dots, prices): (
            &ProjectionRequest,
            &SettledProjection,
            Option<&VolumeDots>,
            (PriceWindow, PriceWindow),
        ),
        (held, fold, pass, (whole, last, near)): HeldSoFar<'_>,
        (refolds_the_same, reusable): (bool, bool),
        reads: &mut BookRead<'_>,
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
        // A tape whose fold stopped short is gone on from, never reused, and
        // so is a partial tape a dropped fold left published.
        let reusable = held
            .as_ref()
            .filter(|_| reusable && pass.pending == 0 && near.is_none());
        if let Some(reused) = reusable.and_then(|held| {
            held.reused_at(
                (latest_end, window_ms),
                dots,
                retained,
                (&self.history, prices.1, settled.effective_grouping, lead),
                refolds_the_same,
            )
        }) {
            return Some((reused, None, FoldPass::default(), None));
        }
        let previous = held.as_deref().zip(fold);
        let step = FoldStep {
            pieces: self.view.held_fold_pieces(),
            whole,
        };
        let (tape, fold, pass) = continue_past_tape(
            &self.history,
            PastBars {
                first_bar_index: request.first_bar_index,
                closed: &request.closed,
                partial: request.partial.as_ref(),
            },
            (end_ms, window_ms, reference_ms),
            prices,
            settled,
            dots,
            lead,
            previous,
            reads,
            Some(step),
        )?;
        // While the tape folds, the last whole one is drawn if it reaches
        // the stretch nearest the edge, else the marks so far beside the
        // book nearest the edge, read at once.
        // The book is read as far as the first pass folds marks, so no
        // stretch shows book without its prints.
        let budget_ms = FoldStep::marks_ms(step, tape.rungs);
        let anchor_ms = tape.fold_anchor_ms();
        let reaches = |last: &PastTape| {
            last.from_ms <= anchor_ms.saturating_sub(budget_ms).max(tape.from_ms)
                && last.until_ms >= anchor_ms
        };
        let partial = (pass.pending > 0 && !last.is_some_and(reaches)).then(|| {
            // No lead: the insets hold no folded marks yet, so they show
            // the edges carried rather than observed book without its prints.
            let book = ((0, lead.1), prices.1, settled.effective_grouping);
            let heat = read_near_end(&self.history, &tape, book, budget_ms, near);
            // Its marks cover only what is folded so far: no block of it
            // is settled for a painter to keep.
            Arc::new(PastTape {
                heat,
                settled_through_ms: PastTape::PARTIAL,
                ..tape.clone()
            })
        });
        Some((Arc::new(tape), fold, pass, partial))
    }
}
