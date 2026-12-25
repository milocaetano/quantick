//! Where the prints were not recorded: the tape's own coverage, apart from
//! the book's.

use super::*;

impl<C: CaptureSettings> LiquidityHistory<C> {
    /// Stop recording prints from `timestamp_ms` on, an event time: a print
    /// gap opens there unless one is already open.
    pub fn stop_print_recording(&mut self, timestamp_ms: i64, reason: impl Into<String>) {
        if self.is_recording_prints() {
            self.print_gaps.push_back(PrintGap {
                start_ms: timestamp_ms,
                end_ms: None,
                reason: reason.into(),
            });
        }
    }

    /// Record prints again from `timestamp_ms` on: the open print gap ends
    /// there, never before it began.
    pub fn resume_print_recording(&mut self, timestamp_ms: i64) {
        if let Some(gap) = self.print_gaps.back_mut()
            && gap.end_ms.is_none()
        {
            gap.end_ms = Some(timestamp_ms.max(gap.start_ms));
        }
    }

    /// Whether prints are recorded now: no print gap is open.
    #[must_use]
    pub fn is_recording_prints(&self) -> bool {
        self.print_gaps
            .back()
            .is_none_or(|gap| gap.end_ms.is_some())
    }

    /// The kept print gaps, oldest first.
    pub fn print_coverage_gaps(&self) -> impl Iterator<Item = &PrintGap> {
        self.print_gaps.iter()
    }

    /// Drop the print gaps that ended at or before `cutoff_ms`.
    pub(super) fn prune_print_gaps(&mut self, cutoff_ms: i64) {
        while self
            .print_gaps
            .front()
            .and_then(|gap| gap.end_ms)
            .is_some_and(|end| end <= cutoff_ms)
        {
            self.print_gaps.pop_front();
        }
        if let Some(gap) = self.print_gaps.front_mut() {
            gap.start_ms = gap.start_ms.max(cutoff_ms);
        }
    }
}

#[cfg(test)]
#[path = "print_gaps_tests.rs"]
mod tests;
