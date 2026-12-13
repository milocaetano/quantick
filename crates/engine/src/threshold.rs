//! The generic threshold accumulator shared by tick, volume and dollar bars, parameterised by a [`Measure`].
//! Boundary rule: a trade is never split, so the whole trade joins the bar it completes (volume and
//! dollar bars may overshoot) and the overshoot is not carried: the accumulator resets to zero.

use rust_decimal::Decimal;

use crate::builder::LatePrints;
use crate::{Bar, BarBuilder, BarBuilderDiagnostics, BarProgress, Trade};

/// How much one trade contributes toward closing a bar. Usually a zero-sized marker
/// ([`crate::TickMeasure`], volume, dollar); custom measures reuse the same closing logic.
pub trait Measure {
    /// The contribution of `trade` to the running total.
    ///
    /// Must be non-negative for the closing rule to make sense.
    fn of(&self, trade: &Trade) -> Decimal;
}

/// Builds bars that close when an accumulated [`Measure`] reaches a threshold.
/// See the [module docs](self) for the boundary rule.
#[derive(Debug, Clone)]
pub struct ThresholdBarBuilder<M: Measure> {
    threshold: Decimal,
    measure: M,
    acc: Decimal,
    current: Option<Bar>,
    late_prints: LatePrints,
}

impl<M: Measure> ThresholdBarBuilder<M> {
    /// Create a builder that closes a bar once the accumulated measure reaches `threshold`.
    /// # Panics
    /// Panics if `threshold <= 0`: coercing it silently would violate data honesty.
    pub fn new(threshold: Decimal, measure: M) -> Self {
        assert!(
            threshold > Decimal::ZERO,
            "bar threshold must be > 0, got {threshold}"
        );
        Self {
            threshold,
            measure,
            acc: Decimal::ZERO,
            current: None,
            late_prints: LatePrints::default(),
        }
    }

    /// The configured threshold.
    #[must_use]
    pub fn threshold(&self) -> Decimal {
        self.threshold
    }
}

impl<M: Measure + Send> BarBuilder for ThresholdBarBuilder<M> {
    fn push(&mut self, trade: &Trade) -> Option<Bar> {
        self.late_prints.observe(trade.timestamp_ms);
        match &mut self.current {
            None => self.current = Some(Bar::opened_by(trade)),
            Some(bar) => bar.extend(trade),
        }
        // Saturating: the measure comes from untrusted feed data. A saturated total is `>= threshold`
        // and closes the bar deterministically.
        self.acc = self.acc.saturating_add(self.measure.of(trade));
        if self.acc >= self.threshold {
            self.acc = Decimal::ZERO;
            self.current.take()
        } else {
            None
        }
    }

    fn push_into(&mut self, trade: &Trade, closed: &mut Vec<Bar>) -> usize {
        closed.extend(self.push(trade));
        0
    }

    fn partial(&self) -> Option<&Bar> {
        self.current.as_ref()
    }

    /// The accumulator itself; reported between bars as a plain zero (nothing taken yet).
    fn progress(&self) -> Option<BarProgress> {
        Some(BarProgress {
            done: self.acc,
            target: self.threshold,
        })
    }

    fn diagnostics(&self) -> BarBuilderDiagnostics {
        BarBuilderDiagnostics {
            late_prints: self.late_prints.count(),
            ..BarBuilderDiagnostics::default()
        }
    }
}

#[cfg(test)]
#[path = "threshold_tests.rs"]
mod threshold_tests;
