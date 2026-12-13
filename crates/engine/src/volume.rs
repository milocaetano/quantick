//! Volume bars: close after `N` units traded.
//! The [generic threshold accumulator](crate::ThresholdBarBuilder) with the measure "traded
//! quantity" ([`VolumeMeasure`]); a bar can overshoot `N` since a trade is never split.

use rust_decimal::Decimal;

use crate::{
    Bar, BarBuilder, BarBuilderDiagnostics, BarProgress, ThresholdBarBuilder, Trade,
    threshold::Measure,
};

/// The volume measure: every trade contributes its traded quantity.
#[derive(Debug, Clone, Copy, Default)]
pub struct VolumeMeasure;

impl Measure for VolumeMeasure {
    fn of(&self, trade: &Trade) -> Decimal {
        trade.quantity
    }
}

/// Builds volume bars: closes on the trade that brings cumulative quantity to `units` or beyond.
#[derive(Debug, Clone)]
pub struct VolumeBarBuilder {
    inner: ThresholdBarBuilder<VolumeMeasure>,
}

impl VolumeBarBuilder {
    /// Create a builder that closes a bar every `units` of traded quantity.
    /// # Panics
    /// Panics if `units <= 0` (see [`ThresholdBarBuilder::new`]).
    #[must_use]
    pub fn new(units: Decimal) -> Self {
        Self {
            inner: ThresholdBarBuilder::new(units, VolumeMeasure),
        }
    }

    /// The configured per-bar traded quantity.
    #[must_use]
    pub fn units(&self) -> Decimal {
        self.inner.threshold()
    }
}

impl BarBuilder for VolumeBarBuilder {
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
#[path = "volume_tests.rs"]
mod volume_tests;
