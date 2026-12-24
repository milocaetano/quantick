//! The runs of a bar without a tape that can still be drawn.
//!
//! Contract: a window draws at most `cells` bands and ranks them by size
//! ([`crate::projection::heat_cells`]), and no later run weakens a bigger
//! one, so a bar keeps its `cells` strongest runs and counts the rest: what
//! it draws equals what all its runs would. A run still standing where the
//! reading stopped stays whatever its size, until its end is known.
//! Owners: the closed bars' blocks and [`super::growing`].
use std::cmp::Reverse;
use std::collections::BTreeMap;

use super::{Piece, sweep_order};

/// A bar's strongest runs and how many weaker ones were left out.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Strongest {
    pub(super) pieces: Vec<Piece>,
    pub(super) dropped: usize,
}

impl Strongest {
    /// The `cells` strongest of `pieces`, every run of a closed bar.
    pub(super) fn of(pieces: Vec<Piece>, cells: usize) -> Self {
        let runs = Self { pieces, dropped: 0 };
        runs.closed(cells)
    }

    /// The bar closed: its `cells` strongest runs, in one order however they
    /// were read, so a block is the same built at its seal or late.
    pub(super) fn closed(mut self, cells: usize) -> Self {
        self.keep(cells, None);
        self.sort();
        self
    }

    fn sort(&mut self) {
        (self.pieces).sort_unstable_by(|a, b| sweep_order(&a.run, &b.run));
    }

    /// Add the runs of the stretch that begins at `cut_ms`, where the ones
    /// before stopped, and ends at `to_ms`; runs date from `restarted` on.
    pub(super) fn add(
        &mut self,
        stretch: Vec<Piece>,
        (cut_ms, to_ms): (i64, i64),
        restarted: i64,
        cells: usize,
    ) {
        let mut standing: BTreeMap<_, usize> = (self.pieces.iter().enumerate())
            .filter(|(_, piece)| piece.run.end_ms == cut_ms)
            .map(|(at, piece)| (level(piece), at))
            .collect();
        for piece in stretch {
            let run = &piece.run;
            let before = (piece.continues && run.start_ms == cut_ms)
                .then(|| standing.remove(&level(&piece)))
                .flatten()
                .map(|at| &mut self.pieces[at].run)
                .filter(|before| {
                    let dated = |since_ms: i64| since_ms.max(restarted);
                    (before.quantity, before.peak, dated(before.since_ms))
                        == (run.quantity, run.peak, dated(run.since_ms))
                });
            match before {
                Some(before) => before.end_ms = run.end_ms,
                None => self.pieces.push(piece),
            }
        }
        // A quarter over, so not every build ranks them.
        if self.pieces.len() > cells.saturating_add(cells / 4) {
            self.keep(cells, Some(to_ms));
            self.sort();
        }
    }

    /// Leave out all but the `cells` strongest and those ending at
    /// `standing_ms`.
    fn keep(&mut self, cells: usize, standing_ms: Option<i64>) {
        if self.pieces.len() <= cells {
            return;
        }
        let rank = |piece: &Piece| {
            let run = &piece.run;
            (
                Reverse(run.quantity),
                run.generation,
                run.price_bucket,
                run.start_ms,
                run.end_ms,
                run.side,
            )
        };
        (self.pieces).select_nth_unstable_by(cells, |a, b| rank(a).cmp(&rank(b)));
        let weaker = self.pieces.split_off(cells);
        let ranked = weaker.len();
        let stands = |piece: &Piece| standing_ms == Some(piece.run.end_ms);
        self.pieces.extend(weaker.into_iter().filter(stands));
        self.dropped += ranked - (self.pieces.len() - cells);
    }
}

fn level(piece: &Piece) -> (u64, crate::history::RestingSide, rust_decimal::Decimal) {
    let run = &piece.run;
    (run.generation, run.side, run.price_bucket)
}
