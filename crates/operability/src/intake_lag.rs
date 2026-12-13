//! How long a live print waits inside this process before paper trading sees it.
//!
//! The figure is the drain's receipt stamp (`received_at_ms`, read once when
//! a drain reaches its first live print) subtracted from the moment the
//! paper-trading stage runs for that print: the time a print spends inside
//! one drain, waiting behind the prints ahead of it. Time a print sat in the
//! feed channel before the drain began is not in it — the arrival figures
//! beside it in the health diagnostics carry that.
//!
//! Both stamps are wall-clock milliseconds, so a print handled within the
//! same millisecond reads zero, and a forward clock step between the two
//! stamps reads as lag; a backward step is recorded as zero and counted in
//! [`IntakeLagSummary::clamped`].
//!
//! The owner is told the time — both stamps arrive as arguments — so the
//! window keeps the clock and this module stays headless and deterministic.
//! Only the newest [`INTAKE_LAG_WINDOW`] samples are kept: the readout
//! describes the present tape, not the whole session, and memory stays fixed.

/// How many of the newest prints the percentiles cover.
pub const INTAKE_LAG_WINDOW: usize = 1_024;

/// A bounded window of per-print intake lags, in milliseconds.
#[derive(Clone, Debug, Default)]
pub struct IntakeLag {
    /// Ring storage of `(lag_ms, clamped)`; grows to [`INTAKE_LAG_WINDOW`]
    /// and is then overwritten.
    samples: Vec<(i64, bool)>,
    /// Where the next sample lands once the ring is full.
    next: usize,
    /// Kept samples whose stamps ran backwards and were recorded as zero.
    clamped: u64,
}

/// The window summarised; nearest-rank percentiles over the kept samples.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IntakeLagSummary {
    pub p50_ms: i64,
    pub p99_ms: i64,
    pub max_ms: i64,
    /// Samples the percentiles cover, at most [`INTAKE_LAG_WINDOW`].
    pub samples: u64,
    /// Of those samples, the ones whose stage stamp preceded the receipt
    /// stamp (a wall-clock step back), counted as zero lag rather than dropped.
    pub clamped: u64,
}

impl IntakeLag {
    /// Record one print: received at `received_at_ms`, reached paper trading
    /// at `now_ms`. A stage stamp before the receipt stamp records zero and
    /// is counted in [`IntakeLagSummary::clamped`].
    pub fn record(&mut self, received_at_ms: i64, now_ms: i64) {
        let lag = now_ms.saturating_sub(received_at_ms);
        let sample = (lag.max(0), lag < 0);
        if self.samples.len() < INTAKE_LAG_WINDOW {
            self.samples.push(sample);
        } else {
            let (_, evicted_clamped) = std::mem::replace(&mut self.samples[self.next], sample);
            self.clamped -= u64::from(evicted_clamped);
            self.next = (self.next + 1) % INTAKE_LAG_WINDOW;
        }
        self.clamped += u64::from(sample.1);
    }

    /// Forget every sample; a new feed session starts its own window.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The window's percentiles, or `None` before the first sample.
    #[must_use]
    pub fn summary(&self) -> Option<IntakeLagSummary> {
        if self.samples.is_empty() {
            return None;
        }
        let mut sorted: Vec<i64> = self.samples.iter().map(|&(lag, _)| lag).collect();
        sorted.sort_unstable();
        Some(IntakeLagSummary {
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
#[path = "intake_lag_tests.rs"]
mod intake_lag_tests;
