//! Which of a chart's retained prints each of its bars holds, for every rule.
//!
//! A builder cuts each bar from consecutive prints of the tape, counted by
//! the bar's `trade_count`, except prints it leaves uncounted, which belong
//! to no bar. So a bar is a span of tape positions, less the uncounted
//! prints inside it, which only a deal bar forming across a counter silence
//! has.
//!
//! It also holds the feed gaps the tab remembers, the stretches no print
//! covers, so a bar can say whether one touches it. They outlive a rebuild.
use std::ops::Range;

use quantick_engine::Bar;

/// The tape positions of every closed bar's prints and of the forming one's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrintRanges {
    closed: Vec<BarPrints>,
    /// Where the forming bar's prints start, or the next bar's.
    start: usize,
    /// Uncounted prints inside the forming bar, ascending.
    skipped: Vec<usize>,
    /// The feed gaps, `(from_ms, to_ms)`, oldest first.
    gaps: Vec<(i64, i64)>,
}

/// One closed bar's prints: `span`, less the uncounted positions in `skipped`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BarPrints {
    span: Range<usize>,
    skipped: Box<[usize]>,
}

impl PrintRanges {
    /// Forget every bar's prints, as a full rebuild does; the gaps stay.
    pub(crate) fn reset(&mut self) {
        self.closed.clear();
        self.start = 0;
        self.skipped.clear();
    }

    /// Hold `gaps`, the feed gaps the tab remembers now, unless they are
    /// already held.
    pub fn note_gaps(&mut self, gaps: &[(i64, i64)]) {
        if self.gaps != gaps {
            self.gaps.clear();
            self.gaps.extend_from_slice(gaps);
        }
    }

    /// The feed gaps last noted.
    #[must_use]
    pub fn gaps(&self) -> &[(i64, i64)] {
        &self.gaps
    }

    /// Take print `index`, which closed the bars `closed`, oldest first; it
    /// was `uncounted` by the builder, which is `forming` a bar after it.
    pub(crate) fn observe(&mut self, index: usize, uncounted: bool, forming: bool, closed: &[Bar]) {
        for bar in closed {
            let count = usize::try_from(bar.trade_count).unwrap_or(usize::MAX);
            let mut end = self.start.saturating_add(count);
            let inside = self.skipped.iter().take_while(|&&at| {
                let within = at < end;
                end += usize::from(within);
                within
            });
            let skipped: Box<[usize]> = inside.copied().collect();
            self.skipped.drain(..skipped.len());
            self.closed.push(BarPrints {
                span: self.start..end,
                skipped,
            });
            self.start = end;
        }
        if uncounted {
            if forming {
                self.skipped.push(index);
            } else {
                self.start = index + 1;
            }
        }
    }

    /// Closed bar `bar`'s prints: their span and the uncounted positions
    /// inside it.
    #[must_use]
    pub fn closed(&self, bar: usize) -> Option<(Range<usize>, &[usize])> {
        (self.closed.get(bar)).map(|prints| (prints.span.clone(), &*prints.skipped))
    }

    /// The forming bar's prints on a tape of `len` prints.
    #[must_use]
    pub fn forming(&self, len: usize) -> (Range<usize>, &[usize]) {
        (self.start.min(len)..len, &self.skipped)
    }
}

#[cfg(test)]
#[path = "print_ranges_tests.rs"]
mod print_ranges_tests;
