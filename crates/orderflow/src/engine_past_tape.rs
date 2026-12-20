//! The native tape held at a past instant, rebuilt with the projection that
//! moves it.
use std::sync::Arc;
use std::time::Duration;

use rust_decimal::Decimal;

use super::project::Stopwatch;
use super::{BookEngine, ProjectionRequest, typical_bar_ms};
use crate::duty_cycle::DutyStage;
use crate::projection::{
    BookRead, HeldBook, HeldFold, PastBars, PastBook, PastFold, PastTape, PriceWindow,
    SettledProjection, VolumeDots, continue_past_tape,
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
    /// The last request was a pan answered with the last frame
    /// ([`super::PAN_INTERVAL`]): the worker must come back for it even if
    /// nothing else arrives.
    pub(super) pan_held: bool,
    /// Engine tests keep a sealed native tape's marks unless they ask
    /// otherwise, so their complete-path oracle can read them.
    #[cfg(test)]
    pub(super) leaves_tape_marks: bool,
}

/// The held tape and what the next fold and read go on from. Its fold and
/// book describe its tape only: a tape no longer held takes them with it.
#[derive(Debug)]
pub(super) struct HeldTape {
    /// Folded again only when its blocks or what they were folded from
    /// change ([`PastTape::reused_at`]).
    pub(super) tape: Arc<PastTape>,
    /// What its marks were folded from (`projection/past_fold.rs`).
    fold: Option<PastFold>,
    /// What its book was read from (`projection/past_book.rs`).
    book: Option<PastBook>,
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
}

impl BookEngine {
    /// Hold the native tape's right edge at `end_ms`, or follow live again
    /// with `None`. Nothing here reads a clock, and the live frame never depends on it.
    pub fn set_tape_end(&mut self, end_ms: Option<i64>) {
        self.view.tape_end_ms = end_ms;
        if end_ms.is_none() {
            self.view.held = None;
        }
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
        let (tape, fold, book) = held.map_or((None, None, None), |held| {
            (Some(held.tape), held.fold, held.book)
        });
        let book = tape.as_ref().map(|tape| Arc::clone(&tape.heat)).zip(book);
        let mut tick = || clock.start();
        let mut reads = BookRead::new(book, &mut tick);
        let drawn = PriceWindow::from_f64_range(request.price_range).and_then(|visible| {
            let ask = (request, settled, dots, (visible, rows));
            let previous = (tape, fold.as_ref());
            self.project_past(ask, previous, refolds_the_same, &mut reads)
        });
        let (book, read) = reads.finish();
        let book_us = read.as_ref().map_or(0, |read| read.cost_us);
        if let Some(HeldBook { outcome, cost_us }) = read
            && self.rebuilds.note_held_book(outcome, cost_us)
        {
            super::live_tape::journal_tape_fold(&self.symbol, "held_book", outcome);
        }
        let spent = clock.since(started);
        let cost_us = u64::try_from(spent.as_micros()).unwrap_or(u64::MAX);
        let (tape, folded) = drawn.unzip();
        let fold = match folded.flatten() {
            Some(HeldFold { fold, outcome }) => {
                if let Some(ended) = clock.start() {
                    let duty = &mut self.rebuilds.duty;
                    let book = Duration::from_micros(book_us);
                    duty.busy(DutyStage::HeldBook, ended, book);
                    duty.busy(DutyStage::HeldTape, ended, spent.saturating_sub(book));
                }
                if self.rebuilds.note_held_tape(outcome, cost_us) {
                    super::live_tape::journal_tape_fold(&self.symbol, "held", outcome);
                }
                Some(fold)
            }
            None => fold,
        };
        self.view.held = tape.map(|tape| HeldTape { tape, fold, book });
    }

    /// The past tape for this request, beside — never inside — its frame,
    /// and what its fold did when it folded. `held` is the tape held so far
    /// and what its marks were folded from; `refolds_the_same` when it was
    /// folded from this request, settings and history, so only the held end
    /// can differ.
    fn project_past(
        &self,
        (request, settled, dots, prices): (
            &ProjectionRequest,
            &SettledProjection,
            Option<&VolumeDots>,
            (PriceWindow, PriceWindow),
        ),
        (held, fold): (Option<Arc<PastTape>>, Option<&PastFold>),
        refolds_the_same: bool,
        reads: &mut BookRead<'_>,
    ) -> Option<(Arc<PastTape>, Option<HeldFold>)> {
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
        if let Some(reused) = held.as_ref().and_then(|held| {
            held.reused_at(
                (latest_end, window_ms),
                dots,
                retained,
                (&self.history, prices.1, settled.effective_grouping, lead),
                refolds_the_same,
                reads,
            )
        }) {
            return Some((Arc::new(reused), None));
        }
        let previous = held.as_deref().zip(fold);
        continue_past_tape(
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
        )
        .map(|(tape, fold)| (Arc::new(tape), fold))
    }
}
