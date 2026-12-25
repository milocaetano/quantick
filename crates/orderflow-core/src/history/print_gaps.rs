//! Where the prints were not recorded: the tape's own coverage, apart from
//! the book's.

use super::*;

impl<C: CaptureSettings> LiquidityHistory<C> {
    /// Stop recording prints from `timestamp_ms` on, an event time: a print
    /// gap opens unless one is already open. It opens no later than just
    /// past the newest print, since prints before `timestamp_ms` may still be
    /// owed, and never before the previous gap's end.
    pub fn stop_print_recording(&mut self, timestamp_ms: i64, reason: impl Into<String>) {
        if self.is_recording_prints() {
            let owed_from = self.latest_print_ms.map_or(timestamp_ms, |latest| {
                timestamp_ms.min(latest.saturating_add(1))
            });
            let previous_end = self.print_gaps.back().and_then(|gap| gap.end_ms);
            self.print_gaps.push_back(PrintGap {
                start_ms: owed_from.max(previous_end.unwrap_or(i64::MIN)),
                end_ms: None,
                reason: reason.into(),
            });
        }
    }

    /// Record prints again from `timestamp_ms` on: the open print gap ends
    /// there; one that would end at or before its start is dropped.
    pub fn resume_print_recording(&mut self, timestamp_ms: i64) {
        if let Some(gap) = self.print_gaps.back_mut()
            && gap.end_ms.is_none()
        {
            if timestamp_ms > gap.start_ms {
                gap.end_ms = Some(timestamp_ms);
            } else {
                self.print_gaps.pop_back();
            }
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
