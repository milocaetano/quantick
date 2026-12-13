//! Dollar bars: close after `N` notional traded.
//! Notional (`price * quantity`) accumulates as exact [`rust_decimal::Decimal`], never `f64`.
//! Built on the [generic threshold accumulator](crate::ThresholdBarBuilder).

use rust_decimal::Decimal;

use crate::{
    Bar, BarBuilder, BarBuilderDiagnostics, BarProgress, ThresholdBarBuilder, Trade,
    threshold::Measure,
};

/// The dollar measure: every trade contributes its notional `price * quantity`.
#[derive(Debug, Clone, Copy, Default)]
pub struct DollarMeasure;

impl Measure for DollarMeasure {
    fn of(&self, trade: &Trade) -> Decimal {
        trade.notional()
    }
}

/// Builds dollar bars: closes on the trade that brings cumulative notional to `notional` or beyond.
#[derive(Debug, Clone)]
pub struct DollarBarBuilder {
    inner: ThresholdBarBuilder<DollarMeasure>,
}

impl DollarBarBuilder {
    /// Create a builder that closes a bar every `notional` of traded value.
    /// # Panics
    /// Panics if `notional <= 0` (see [`ThresholdBarBuilder::new`]).
    #[must_use]
    pub fn new(notional: Decimal) -> Self {
        Self {
            inner: ThresholdBarBuilder::new(notional, DollarMeasure),
        }
    }

    /// The configured per-bar notional threshold.
    #[must_use]
    pub fn notional(&self) -> Decimal {
        self.inner.threshold()
    }
}

impl BarBuilder for DollarBarBuilder {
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
#[path = "dollar_tests.rs"]
mod dollar_tests;
