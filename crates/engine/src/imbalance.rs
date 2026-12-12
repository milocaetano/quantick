//! Imbalance bars (López de Prado): close when `|theta| = |sum(s)|`, `s = ±w` by aggressor, reaches
//! `max(E[T] * |E[s]|, floor)`; `E[T]` is the fixed `target_trades`, the floor `round(sqrt(target))` weights.
//! Units ([`ImbalanceUnit`]) change only `w`; counts (warm-up, cap `3x`) stay in trades. Decimal only.
//! The first bar closes at exactly `target_trades` (warm-up). Trades fold a print in before the
//! test; weighted units test it against prior expectations, so a giant print cannot lift its own bar.

use rust_decimal::Decimal;

use crate::builder::LatePrints;
use crate::{
    Bar, BarBuilder, BarBuilderDiagnostics, DollarMeasure, Measure as _, Side, TickMeasure, Trade,
    VolumeMeasure,
};

/// `sqrt(n)` rounded to the nearest integer, in exact integer arithmetic.
/// Subtraction form so a target near `u64::MAX` cannot overflow.
const fn rounded_isqrt(n: u64) -> u64 {
    let k = n.isqrt();
    if n - k * k > k { k + 1 } else { k }
}

/// A bar always closes after `CAP_MULT * target_trades` trades; a backstop, not the rule.
const CAP_MULT: u64 = 3;

/// What `theta` accumulates; it changes the weight `w`, never what `target_trades` counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImbalanceUnit {
    /// `w = 1`: tick imbalance bars.
    Trades,
    /// `w = quantity`: volume imbalance bars.
    Volume,
    /// `w = price * quantity`: dollar imbalance bars.
    Dollar,
}

impl ImbalanceUnit {
    /// Every unit, in the order the UI offers them.
    pub const ALL: [Self; 3] = [Self::Trades, Self::Volume, Self::Dollar];

    /// The spec token this unit is written as (`imbalance:volume:500`), owned here so the chart and
    /// the backtest cannot drift apart.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trades => "trades",
            Self::Volume => "volume",
            Self::Dollar => "dollar",
        }
    }

    /// Parse a spec token back into a unit, the inverse of [`as_str`](Self::as_str); `None` otherwise.
    #[must_use]
    pub fn parse_token(token: &str) -> Option<Self> {
        match token {
            "trades" => Some(Self::Trades),
            "volume" => Some(Self::Volume),
            "dollar" => Some(Self::Dollar),
            _ => None,
        }
    }

    /// The unsigned weight a trade adds to `theta`; direction comes from the aggressor side alone.
    /// Saturating ([`Trade::notional`]): out-of-range notionals clamp.
    fn weight(self, trade: &Trade) -> Decimal {
        match self {
            Self::Trades => TickMeasure.of(trade),
            Self::Volume => VolumeMeasure.of(trade).abs(),
            Self::Dollar => DollarMeasure.of(trade).abs(),
        }
    }
}

/// Builds imbalance bars: a bar closes when `|theta|` reaches `E[T] * |E[s]|` (module docs).
/// Whole trades only: nothing carries into the next bar.
#[derive(Debug, Clone)]
pub struct ImbalanceBarBuilder {
    target_trades: u64,
    /// What `theta` accumulates: signed ticks, volume or notional.
    unit: ImbalanceUnit,
    /// Per-trade EWMA weight for `E[s]` and `E[w]`: `2 / (target_trades + 1)`.
    alpha_b: Decimal,
    /// `1 - alpha_b`, precomputed: redoing the subtraction per trade rescales `ONE` to scale 28.
    keep_b: Decimal,
    /// `E[T]`: expected trades per bar, the configured target, deliberately not adaptive.
    e_t: Decimal,
    /// `round(sqrt(target_trades))` typical trades' worth of weight in the floor; never zero.
    floor_trades: Decimal,
    /// Expected signed weight per trade, primed from zero as trades arrive.
    e_s: Decimal,
    /// Typical unsigned weight per trade: an EWMA primed with the first trade's weight. The trades unit
    /// never sets it (weight is 1, the floor is `floor_trades` alone).
    e_w: Option<Decimal>,
    /// Signed imbalance of the in-progress bar, in the configured unit.
    theta: Decimal,
    /// Trades in the in-progress bar.
    count: u64,
    /// Whether the warm-up bar has closed and the adaptive rule is active.
    warmed_up: bool,
    current: Option<Bar>,
    late_prints: LatePrints,
}

impl ImbalanceBarBuilder {
    /// Create a builder targeting about `target_trades` trades per bar. Panics if it is zero.
    #[must_use]
    pub fn new(target_trades: u64) -> Self {
        Self::with_unit(target_trades, ImbalanceUnit::Trades)
    }

    /// Create a builder whose `theta` accumulates in `unit`. Panics if `target_trades` is zero.
    #[must_use]
    pub fn with_unit(target_trades: u64, unit: ImbalanceUnit) -> Self {
        assert!(
            target_trades >= 1,
            "imbalance bar target_trades must be >= 1, got {target_trades}"
        );
        let alpha_b = Decimal::from(2) / Decimal::from(target_trades.saturating_add(1));
        Self {
            target_trades,
            unit,
            alpha_b,
            keep_b: Decimal::ONE - alpha_b,
            e_t: Decimal::from(target_trades),
            // `target_trades >= 1` is asserted above and `rounded_isqrt(1)` is 1, so the floor is never below
            // one typical trade: a bar cannot close on its opening trade.
            floor_trades: Decimal::from(rounded_isqrt(target_trades)),
            e_s: Decimal::ZERO,
            e_w: None,
            theta: Decimal::ZERO,
            count: 0,
            warmed_up: false,
            current: None,
            late_prints: LatePrints::default(),
        }
    }

    /// The configured target (expected trades per bar in balanced flow).
    #[must_use]
    pub fn target_trades(&self) -> u64 {
        self.target_trades
    }

    /// The measure `theta` accumulates in.
    #[must_use]
    pub fn unit(&self) -> ImbalanceUnit {
        self.unit
    }

    /// The hard cap: a bar always closes at this many trades, so a consumer reporting why bars closed
    /// reads the rule instead of guessing it.
    #[must_use]
    pub fn hard_cap_trades(&self) -> u64 {
        CAP_MULT.saturating_mul(self.target_trades)
    }

    /// Does the in-progress bar close, given the current expectations?
    fn should_close(&self) -> bool {
        if !self.warmed_up {
            return self.count >= self.target_trades;
        }
        if self.count >= self.hard_cap_trades() {
            return true;
        }
        let threshold = self.threshold();
        // All-zero weights (a size unit over a size-less tape): theta and threshold are both zero, and
        // closing on `0 >= 0` would cascade one-trade bars. Such a bar closes only at the cap.
        threshold > Decimal::ZERO && self.theta.abs() >= threshold
    }

    /// The imbalance a bar must reach: `E[T] * |E[s]|`, floored at [`noise_floor`](Self::noise_floor).
    /// Saturating: a saturated threshold means no imbalance close; the cap still bounds the bar.
    fn threshold(&self) -> Decimal {
        self.e_t
            .saturating_mul(self.e_s.abs())
            .max(self.noise_floor())
    }

    /// The imbalance balanced flow reaches in `target_trades` trades: `round(sqrt(target))` typical weights.
    /// The trades unit skips the multiply (weight 1); the zero fallback keeps this total.
    fn noise_floor(&self) -> Decimal {
        match self.unit {
            ImbalanceUnit::Trades => self.floor_trades,
            _ => self
                .floor_trades
                .saturating_mul(self.e_w.unwrap_or(Decimal::ZERO)),
        }
    }

    /// Fold one trade's signed weight into the running expectations; the unsigned weight is derived
    /// as `s.abs()` so the two cannot be passed inconsistently.
    fn absorb(&mut self, s: Decimal) {
        self.e_s = self
            .alpha_b
            .saturating_mul(s)
            .saturating_add(self.keep_b.saturating_mul(self.e_s));
        // The trades unit skips the typical-weight EWMA: its weight is 1, so the floor is a constant.
        if self.unit != ImbalanceUnit::Trades {
            let w = s.abs();
            self.e_w = Some(match self.e_w {
                None => w,
                Some(prev) => self
                    .alpha_b
                    .saturating_mul(w)
                    .saturating_add(self.keep_b.saturating_mul(prev)),
            });
        }
    }

    /// Close the in-progress bar: reset the per-bar accumulators (no carry) and hand the bar out.
    /// `E[T]` stays untouched: feeding the length back into it is the loop the fixed target removed.
    fn close_bar(&mut self) -> Option<Bar> {
        self.warmed_up = true;
        self.theta = Decimal::ZERO;
        self.count = 0;
        self.current.take()
    }
}

impl BarBuilder for ImbalanceBarBuilder {
    fn push(&mut self, trade: &Trade) -> Option<Bar> {
        self.late_prints.observe(trade.timestamp_ms);
        match &mut self.current {
            None => self.current = Some(Bar::opened_by(trade)),
            Some(bar) => bar.extend(trade),
        }
        self.count += 1;
        let w = self.unit.weight(trade);
        let s = match trade.side {
            Side::Buy => w,
            Side::Sell => -w,
        };
        self.theta = self.theta.saturating_add(s);

        // Trades fold the print in first; weighted units judge it against the expectations formed
        // before it, so a giant print cannot raise its own threshold (module docs).
        let close = if self.unit == ImbalanceUnit::Trades {
            self.absorb(s);
            self.should_close()
        } else {
            let close = self.should_close();
            self.absorb(s);
            close
        };

        if close { self.close_bar() } else { None }
    }

    fn push_into(&mut self, trade: &Trade, closed: &mut Vec<Bar>) -> usize {
        closed.extend(self.push(trade));
        0
    }

    fn partial(&self) -> Option<&Bar> {
        self.current.as_ref()
    }

    /// `theta` itself: zero right after a close, since the close resets it.
    fn running_imbalance(&self) -> Option<Decimal> {
        Some(self.theta)
    }

    fn diagnostics(&self) -> BarBuilderDiagnostics {
        BarBuilderDiagnostics {
            late_prints: self.late_prints.count(),
            ..BarBuilderDiagnostics::default()
        }
    }
}

#[cfg(test)]
#[path = "imbalance_tests.rs"]
mod imbalance_tests;
