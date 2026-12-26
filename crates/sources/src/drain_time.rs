//! Drain time: from drain start to drain end, per live print.
//!
//! A tab's drain starts at the stamp every print of it takes
//! (`received_at_ms`, told once as that tab's drain begins) and ends when the
//! window reads the clock once, right after the drain returns. Each live print
//! the drain carried records that one figure, so the window is the drain's
//! duration weighted by its prints. It says nothing about how long a given
//! print waited for a given stage, and time a print sat in the feed channel
//! before the drain began is not in it — the arrival figures beside it in the
//! health diagnostics carry that.
//!
//! Both stamps are wall-clock milliseconds, so a drain within one millisecond
//! reads zero, and a forward clock step between the two stamps reads as drain
//! time; a backward step is recorded as zero and counted in
//! [`DrainTimeSummary::clamped`].
//!
//! The owner is told the time — both stamps arrive as arguments — so the
//! window keeps the clock and this module stays headless and deterministic.
//! Only the newest [`DRAIN_TIME_WINDOW`] samples are kept: the readout
//! describes the present tape, not the whole session, and memory stays fixed.

/// How many of the newest prints the percentiles cover.
pub const DRAIN_TIME_WINDOW: usize = 1_024;

/// A bounded window of per-print drain times, in milliseconds.
#[derive(Clone, Debug, Default)]
pub struct DrainTime {
    /// Ring storage of `(drain_ms, clamped)`; grows to [`DRAIN_TIME_WINDOW`]
    /// and is then overwritten.
    samples: Vec<(i64, bool)>,
    /// Where the next sample lands once the ring is full.
    next: usize,
    /// Kept samples whose stamps ran backwards and were recorded as zero.
    clamped: u64,
}

/// The window summarised; nearest-rank percentiles over the kept samples.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DrainTimeSummary {
    pub p50_ms: i64,
    pub p99_ms: i64,
    pub max_ms: i64,
    /// Samples the percentiles cover, at most [`DRAIN_TIME_WINDOW`].
    pub samples: u64,
    /// Of those samples, the ones whose drain-end stamp preceded the
    /// drain-start stamp (a wall-clock step back), counted as zero rather
    /// than dropped.
    pub clamped: u64,
}

impl DrainTime {
    /// Record one print of a drain that started at `drain_start_ms` and
    /// ended at `drain_end_ms`. An end before the start records zero and is
    /// counted in [`DrainTimeSummary::clamped`].
    pub fn record(&mut self, drain_start_ms: i64, drain_end_ms: i64) {
        let span = drain_end_ms.saturating_sub(drain_start_ms);
        let sample = (span.max(0), span < 0);
        if self.samples.len() < DRAIN_TIME_WINDOW {
            self.samples.push(sample);
        } else {
            let (_, evicted_clamped) = std::mem::replace(&mut self.samples[self.next], sample);
            self.clamped -= u64::from(evicted_clamped);
            self.next = (self.next + 1) % DRAIN_TIME_WINDOW;
        }
        self.clamped += u64::from(sample.1);
    }

    /// Forget every sample; a new feed session starts its own window.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The window's percentiles, or `None` before the first sample.
    #[must_use]
    pub fn summary(&self) -> Option<DrainTimeSummary> {
        if self.samples.is_empty() {
            return None;
        }
        let mut sorted: Vec<i64> = self.samples.iter().map(|&(span, _)| span).collect();
        sorted.sort_unstable();
        Some(DrainTimeSummary {
            p50_ms: nearest_rank(&sorted, 50),
            p99_ms: nearest_rank(&sorted, 99),
            max_ms: sorted[sorted.len() - 1],
            samples: sorted.len() as u64,
            clamped: self.clamped,
        })
    }
}

/// The nearest-rank `percent`th value of a non-empty, ascending slice.
fn nearest_rank(sorted: &[i64], percent: usize) -> i64 {
    let rank = (sorted.len() * percent).div_ceil(100).max(1);
    sorted[rank - 1]
}

#[cfg(test)]
#[path = "drain_time_tests.rs"]
mod drain_time_tests;
