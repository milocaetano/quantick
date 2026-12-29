//! A window's book read in pieces, so no build holds the worker for long.
//!
//! Contract: a build with more than [`PIECE_RUNS`] closed runs to read reads
//! about that many, adds them to their bars ([`super::growing`]) and answers
//! the bars that can be drawn. It reads from the window's newest bar back,
//! or from the middle of the view out when the view left the newest bar. A
//! bar added up in pieces equals one read of it, so the last piece leaves
//! what one whole build leaves. Owner: [`HeatBlocks::assemble`].
use std::ops::Range;

use super::bar_dots::READ_RUNS;
use super::{BarKey, HeatAsk, HeatBlocks, SlotSpan};

/// The closed runs one build may read: about 30 ms of a full-depth BTC book.
pub(crate) const PIECE_RUNS: usize = 20_000;

/// The longest stretch of the book read at once.
pub(super) const STRETCH_MS: i64 = 30_000;

/// The bars of a window whose book is read, as positions in it; empty, at
/// the first to be read, while not even that one is.
pub(crate) type ReadyBars = Range<usize>;

/// How much of its window's book a build reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BookRead {
    /// All of it.
    Whole,
    /// All of it when at most `whole` runs are left, else one piece of about
    /// `runs`, and nothing is drawn.
    Piece {
        whole: usize,
        runs: usize,
        /// The window's last bar is the newest of the series.
        from_newest: bool,
    },
    /// None: it draws what earlier pieces read.
    SoFar,
}

/// The positions of `count` bars in the order they are read.
fn reading_order(count: usize, from_newest: bool) -> Vec<usize> {
    if from_newest {
        return (0..count).rev().collect();
    }
    let middle = count / 2;
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|&at| (at.abs_diff(middle), at));
    order
}

impl HeatBlocks {
    /// Read one piece of what `slots` lack, `unread` naming those no block
    /// draws, when more than [`BookRead::Piece::whole`] is left; the bars that
    /// can be drawn then.
    pub(super) fn read_piece(
        &mut self,
        ask: &HeatAsk<'_>,
        (slots, unread): (&[SlotSpan], &[bool]),
        (sealed, floor): (Option<i64>, Option<i64>),
        restarted: i64,
    ) -> Option<ReadyBars> {
        let BookRead::Piece {
            whole,
            runs: most,
            from_newest,
        } = ask.read
        else {
            return None;
        };
        self.growing.begin_pieces(ask, slots);
        let runs = |from_ms: i64, to_ms: i64| match from_ms < to_ms {
            true => ask.history.runs_ended_between(from_ms, to_ms),
            false => 0,
        };
        let mut left: Vec<(i64, i64)> = Vec::with_capacity(slots.len());
        for (at, slot) in slots.iter().enumerate() {
            let shares = |other: Option<&SlotSpan>| {
                other.is_some_and(|other| other.start_ms == slot.start_ms)
            };
            // Bars sharing an open are swept as one, when they are drawn.
            let alone = !shares(slots.get(at + 1))
                && !shares(at.checked_sub(1).and_then(|at| slots.get(at)));
            let gone = floor.is_some_and(|floor| floor >= slot.end_ms);
            left.push(if unread[at] && alone && !gone {
                self.growing.unread(ask, slot, (sealed, floor))
            } else {
                (slot.end_ms, slot.end_ms)
            });
        }
        // The bars' dots are matched as their book is read.
        let mut dots = self.dots_left(ask, slots);
        let matching = (dots.iter().flatten())
            .map(|&(_, from_ms, to_ms)| runs(from_ms, to_ms) / READ_RUNS)
            .sum::<usize>();
        if left.iter().map(|&(from, to)| runs(from, to)).sum::<usize>() + matching <= whole {
            return None;
        }
        self.stats.pieces_read = self.stats.pieces_read.saturating_add(1);
        let order = reading_order(slots.len(), from_newest);
        let mut spent = 0;
        for &at in &order {
            while left[at].0 < left[at].1 && spent < most {
                let (from_ms, end_ms) = left[at];
                // What is evicted is no stretch of its own.
                let held_ms = floor.map_or(from_ms, |floor| floor.max(from_ms));
                let mut step_ms = STRETCH_MS;
                while step_ms > 1_000 && runs(held_ms, held_ms + step_ms) > most {
                    step_ms /= 2;
                }
                let to_ms = held_ms.saturating_add(step_ms).min(end_ms);
                spent += runs(from_ms, to_ms).max(1);
                (self.growing).read_to(
                    ask,
                    (&slots[at], to_ms),
                    (floor, restarted),
                    &mut self.stats,
                );
                left[at].0 = to_ms;
                spent += self.match_read(ask, &mut dots[at], left[at], usize::MAX);
            }
            if left[at].0 >= left[at].1 {
                spent += self.match_read(ask, &mut dots[at], left[at], most.saturating_sub(spent));
            }
        }
        // What a tape is handed is copied as it is read, not all at once.
        if from_newest
            && ask.timeline.lane_start_ms().is_some()
            && ask.history.config().native_tape()
            && let Some(open_ms) = self.growing.newest_from_ms()
        {
            self.log_read(ask, open_ms.saturating_sub(1));
        }
        let read = |at: &usize| left[*at].0 >= left[*at].1 && dots[*at].is_none();
        let drawn: Vec<usize> = order.iter().copied().take_while(|at| read(at)).collect();
        // A bar just opened holds no book to show alone.
        let bare = |at: &usize| left[*at].1 <= slots[*at].start_ms;
        if drawn.iter().all(bare) {
            let next = order.get(drawn.len()).copied()?;
            return Some(next..next);
        }
        let first = drawn.iter().copied().min()?;
        let count = drawn.len();
        Some(first..first + count)
    }

    /// Match what is `left` of a bar's dots, as far as its `book` is read,
    /// for about `most` runs' cost; what it cost.
    fn match_read(
        &mut self,
        ask: &HeatAsk<'_>,
        left: &mut Option<(BarKey, i64, i64)>,
        (book_ms, book_end_ms): (i64, i64),
        most: usize,
    ) -> usize {
        let mut spent = 0;
        while let Some((span, from_ms, end_ms)) = left.as_mut()
            && spent < most
        {
            let to_ms = match book_ms < book_end_ms {
                true => (*end_ms).min(book_ms),
                false => *end_ms,
            };
            if *from_ms >= to_ms {
                break;
            }
            let (cost, through_ms) = self.read_dots(ask, *span, to_ms);
            spent += cost.max(1);
            *from_ms = through_ms;
            if through_ms >= *end_ms {
                *left = None;
            }
        }
        spent
    }
}
