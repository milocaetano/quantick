//! Tick bars: close a bar every `N` trades.
//! The [generic threshold accumulator](crate::ThresholdBarBuilder) with the measure
//! "1 per trade" ([`TickMeasure`]); this module adds an integer `N` and a constructor.

use rust_decimal::Decimal;

use crate::{
    Bar, BarBuilder, BarBuilderDiagnostics, BarProgress, ThresholdBarBuilder, Trade,
    threshold::Measure,
};

/// The tick measure: every trade contributes exactly 1.
#[derive(Debug, Clone, Copy, Default)]
pub struct TickMeasure;

impl Measure for TickMeasure {
    fn of(&self, _trade: &Trade) -> Decimal {
        Decimal::ONE
    }
}

/// Builds tick bars: one closed [`Bar`] per `N` trades; the in-progress bar is
/// [`partial`](BarBuilder::partial). The measure is exactly 1 per trade, so bars never overshoot.
#[derive(Debug, Clone)]
pub struct TickBarBuilder {
    n: u64,
    inner: ThresholdBarBuilder<TickMeasure>,
}

impl TickBarBuilder {
    /// Create a builder that closes a bar every `n` trades.
    /// # Panics
    /// Panics if `n == 0`: coercing it silently would violate data honesty.
    #[must_use]
    pub fn new(n: u64) -> Self {
        assert!(n >= 1, "tick bar size N must be >= 1, got {n}");
        Self {
            n,
            inner: ThresholdBarBuilder::new(Decimal::from(n), TickMeasure),
        }
    }

    /// The configured bar size (trades per bar).
    #[must_use]
    pub fn size(&self) -> u64 {
        self.n
    }
}

impl BarBuilder for TickBarBuilder {
    fn push(&mut self, trade: &Trade) -> Option<Bar> {
        self.inner.push(trade)
    }

    fn push_into(&mut self, trade: &Trade, closed: &mut Vec<Bar>) -> usize {
        closed.extend(self.push(trade));
        0
    }

    fn partial(&self) -> Option<&Bar> {
        self.inner.partial()
    }

    fn progress(&self) -> Option<BarProgress> {
        self.inner.progress()
    }

    fn diagnostics(&self) -> BarBuilderDiagnostics {
        self.inner.diagnostics()
    }
}

#[cfg(test)]
#[path = "tick_tests.rs"]
mod tick_tests;
