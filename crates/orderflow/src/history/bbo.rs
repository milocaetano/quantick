//! The top of the book over time: the best bid and best ask the history's
//! book held, one step per change.
//!
//! Read off the exact book, not the capture's buckets. A step is cut only when either
//! best price or the generation moves; a gap records a book-less step, so a reader
//! never connects the two sides of it.

use quantick_orderbook::OrderBook;
use rust_decimal::Decimal;

use crate::in_force::{InForce, Timed};

/// The book's top from `start_ms` until the next step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BboStep {
    /// First timestamp this top held.
    pub start_ms: i64,
    /// Synchronized generation; `None` while there is no book (a gap).
    pub generation: Option<u64>,
    /// Best bid price, `None` when the bid side is empty.
    pub bid: Option<Decimal>,
    /// Best ask price, `None` when the ask side is empty.
    pub ask: Option<Decimal>,
}

impl Timed for BboStep {
    fn start_ms(&self) -> i64 {
        self.start_ms
    }
}

/// Every retained [`BboStep`], oldest first, start times non-decreasing.
#[derive(Debug, Clone, Default)]
pub struct BboTrail {
    steps: InForce<BboStep>,
}

impl BboTrail {
    pub fn steps(&self) -> impl Iterator<Item = &BboStep> {
        self.steps.steps()
    }

    /// The steps in force anywhere in `[from_ms, until_ms)`: the one holding
    /// at `from_ms` and every one starting before `until_ms`.
    pub fn steps_between(&self, from_ms: i64, until_ms: i64) -> impl Iterator<Item = &BboStep> {
        self.steps.between(from_ms, until_ms)
    }

    /// The step in force at `at_ms`: the last one starting at or before it.
    #[must_use]
    pub fn step_at(&self, at_ms: i64) -> Option<&BboStep> {
        self.steps.at(at_ms)
    }

    /// Bytes the retained steps hold, for the history's byte budget.
    #[must_use]
    pub fn approximate_bytes(&self) -> usize {
        self.steps.approximate_bytes()
    }

    /// Record `book`'s top at `timestamp_ms` under `generation`, when it
    /// differs from the last step. A change at the last step's own instant
    /// replaces it, and one that restores the step before it removes it.
    pub(crate) fn observe(&mut self, timestamp_ms: i64, generation: Option<u64>, book: &OrderBook) {
        let next = BboStep {
            start_ms: timestamp_ms,
            generation,
            bid: book.best_bid().map(|level| level.price()),
            ask: book.best_ask().map(|level| level.price()),
        };
        let top = (next.generation, next.bid, next.ask);
        let moved = |step: &BboStep| (step.generation, step.bid, step.ask) != top;
        if self
            .steps
            .last()
            .is_some_and(|last| last.start_ms == timestamp_ms && moved(last))
        {
            self.steps.pop_last();
        }
        self.steps.observe(next, moved);
    }

    /// Drop every step that ended at or before `cutoff_ms`, keeping the one
    /// still in force there.
    pub(crate) fn truncate_before(&mut self, cutoff_ms: i64) {
        self.steps.prune(cutoff_ms);
    }

    /// Forget every step: the book they describe is gone.
    pub(crate) fn clear(&mut self) {
        self.steps.clear();
    }
}

#[cfg(test)]
#[path = "bbo_tests.rs"]
pub(crate) mod tests;
