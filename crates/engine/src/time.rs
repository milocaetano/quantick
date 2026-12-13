//! Time bars: the baseline reference, driven only by trade timestamps, never a wall clock.
//! A trade falls in the bucket [`crate::time_bucket::time_bucket_start`] names (see
//! [`crate::time_bucket`]). An interval with no trades yields no bar: never fabricate a price.

use rust_decimal::Decimal;

use crate::builder::LatePrints;
use crate::time_bucket::TimeBucketLaw;
use crate::{Bar, BarBuilder, BarBuilderDiagnostics, BarProgress, Trade};

/// Builds time bars: one bar per `interval_ms` interval that contains trades.
/// Feed trades in non-decreasing timestamp order; a bar closes when a later interval's trade
/// arrives. Empty intervals are skipped (see the module docs). A trade stamped before the forming
/// bar's close is a late print: it joins the forming bar and is counted, never opens a bar back in
/// time or moves the close back.
#[derive(Debug, Clone)]
pub struct TimeBarBuilder {
    interval_ms: i64,
    /// The interval's shape, read once: a trade never re-derives it.
    law: TimeBucketLaw,
    bucket_start: i64,
    /// Where the forming bucket ends, exclusive: a trade before it joins on one comparison.
    bucket_end: i64,
    current: Option<Bar>,
    late_prints: LatePrints,
}

impl TimeBarBuilder {
    /// Create a builder with the given interval, in milliseconds.
    /// # Panics
    /// Panics if `interval_ms <= 0`: a non-positive interval has no bucket boundary.
    #[must_use]
    pub fn new(interval_ms: i64) -> Self {
        assert!(
            interval_ms > 0,
            "time bar interval must be > 0 ms, got {interval_ms}"
        );
        #[allow(
            clippy::expect_used,
            reason = "the assert above guarantees interval_ms > 0, and every positive interval has a bucket law"
        )]
        let law =
            TimeBucketLaw::of(interval_ms).expect("a positive interval always has a bucket law");
        Self {
            interval_ms,
            law,
            bucket_start: 0,
            bucket_end: 0,
            current: None,
            late_prints: LatePrints::default(),
        }
    }

    /// The configured interval, in milliseconds.
    #[must_use]
    pub fn interval_ms(&self) -> i64 {
        self.interval_ms
    }
}

impl BarBuilder for TimeBarBuilder {
    fn push(&mut self, trade: &Trade) -> Option<Bar> {
        let time = trade.timestamp_ms;
        // The forming bar holds the latest stamp, so a print before it is one before its close.
        self.late_prints.observe(time);
        // Same interval, or a late print (see the type docs): fold into the forming bar.
        if let Some(bar) = &mut self.current
            && time < self.bucket_end
        {
            bar.extend(trade);
            return None;
        }
        // The first trade, or one in another interval: open a fresh bar and close the forming one.
        self.bucket_start = self.law.start(time);
        self.bucket_end = self.law.end(self.bucket_start);
        self.current.replace(Bar::opened_by(trade))
    }

    fn push_into(&mut self, trade: &Trade, closed: &mut Vec<Bar>) -> usize {
        closed.extend(self.push(trade));
        0
    }

    fn partial(&self) -> Option<&Bar> {
        self.current.as_ref()
    }

    /// Elapsed time of the trades seen against the bucket's own length, never a wall clock.
    /// A quiet stretch freezes the readout: only a later trade closes the bar.
    fn progress(&self) -> Option<BarProgress> {
        let bar = self.current.as_ref()?;
        let length = self.bucket_end - self.bucket_start;
        let elapsed = bar
            .close_time
            .saturating_sub(self.bucket_start)
            .clamp(0, length);
        Some(BarProgress {
            done: Decimal::from(elapsed),
            target: Decimal::from(length),
        })
    }

    fn closes_at_ms(&self) -> Option<i64> {
        self.current.as_ref().map(|_| self.bucket_end)
    }

    fn diagnostics(&self) -> BarBuilderDiagnostics {
        BarBuilderDiagnostics {
            late_prints: self.late_prints.count(),
            ..BarBuilderDiagnostics::default()
        }
    }
}

#[cfg(test)]
#[path = "time_tests.rs"]
mod time_tests;
