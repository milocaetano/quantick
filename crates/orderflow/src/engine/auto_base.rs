//! Sizing the capture price bucket automatically: from a stated tick, the asset price or the tape's grid.
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive as _, ToPrimitive as _};

use super::BookEngine;
use crate::HistoryStatus;

/// Reference price of a snapshot (best bid/ask mid), for sizing the capture
/// bucket. Any level works — only the magnitude matters.
pub(super) fn snapshot_reference_price(snapshot: &quantick_orderbook::BookSnapshot) -> Option<f64> {
    let best_bid = snapshot.bids().iter().map(|level| level.price()).max();
    let best_ask = snapshot.asks().iter().map(|level| level.price()).min();
    let price = match (best_bid, best_ask) {
        (Some(bid), Some(ask)) => (bid + ask) / Decimal::from(2),
        (Some(price), None) | (None, Some(price)) => price,
        (None, None) => return None,
    };
    price.to_f64()
}

/// Capture bucket for a generation, and how it was decided.
///
/// The instrument's tick, when stated, is the finest bucket that can hold liquidity
/// (finer rows stay empty and stripe the map); the price scale sets the coarsest
/// useful one, since a dense book at a fine bucket explodes into RLE runs. The result
/// is at least one tick and always a whole number of ticks.
pub(super) fn capture_base(
    price_step: Option<Decimal>,
    reference_price: Option<f64>,
) -> Option<(Decimal, &'static str)> {
    let derived = reference_price.map(adaptive_base);
    let Some(step) = price_step.filter(|step| *step > Decimal::ZERO) else {
        return derived.map(|base| (base, "derived_from_price"));
    };
    match derived.filter(|derived| *derived > step) {
        // Round up to a whole number of ticks: every bucket edge then falls on
        // a real price the instrument can trade at.
        Some(derived) => match (derived / step).ceil().checked_mul(step) {
            Some(base) => Some((base, "price_step_multiple")),
            None => Some((step, "instrument_price_step")),
        },
        None => Some((step, "instrument_price_step")),
    }
}

/// A capture price bucket proportional to the asset's price, snapped to a
/// 1 / 2 / 5 · 10^k step near `price / 65_000` — so BTC (~65k) lands near $1, an
/// index (~130k) near $2, a ~5k contract near $0.1, and FX stays sub-cent.
/// This keeps the RLE run count affordable without per-asset tuning; falls back to the
/// fine default when the price is unusable.
pub(super) fn adaptive_base(price: f64) -> Decimal {
    if !price.is_finite() || price <= 0.0 {
        return Decimal::new(1, 2);
    }
    let target = (price / 65_000.0).clamp(1e-9, 1e6);
    let pow = 10f64.powf(target.log10().floor());
    let mantissa = target / pow; // in [1, 10)
    let nice = if mantissa < 1.5 {
        1.0
    } else if mantissa < 3.5 {
        2.0
    } else if mantissa < 7.5 {
        5.0
    } else {
        10.0
    };
    Decimal::from_f64(nice * pow).unwrap_or(Decimal::new(1, 2))
}

impl BookEngine {
    /// Adopt a price-derived capture bucket before synchronized book history.
    /// The independent tape may already contain its opening executions.
    pub(super) fn apply_auto_base(&mut self, base: Decimal, source: &'static str) {
        let chosen = self.config.chosen_price_grouping.is_some();
        if chosen || base <= Decimal::ZERO || base == self.config.price_grouping {
            return;
        }
        let reset = if self.config.native_tape() {
            self.history.resize_capture_grouping(base)
        } else {
            self.history.reset_price_grouping(base)
        };
        match reset {
            Ok(_) => {
                self.config.price_grouping = base;
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "HEATMAP_AUTO_BASE",
                    symbol = self.symbol.as_str(),
                    base = %base,
                    source,
                    action = "size_capture_bucket",
                    "auto-sized L2 capture bucket"
                );
            }
            Err(error) => {
                self.log_history_error("auto_base", self.latest_generation.unwrap_or(0), &error);
            }
        }
    }

    /// Size the capture bucket from the price grid the **tape** prints on.
    ///
    /// A feed states the instrument's tick only inside a depth snapshot, so a replay or
    /// any feed without L2 would stay on the fine default; the tape knows the grid,
    /// because every print lands on it. `reference_price` is the chart's own price
    /// magnitude, which `capture_base` needs to fold a tick up; `None` where the tape
    /// has not shown a price yet.
    ///
    /// A venue-stated step always wins: this is the fallback for a chart that was never
    /// told. Skipped once the trader sets the base by hand. Goes through `capture_base`,
    /// so the ladder and the liquidity map are sized by one rule.
    pub fn size_from_tape(&mut self, step: Decimal, reference_price: Option<Decimal>) {
        // A capture resize discards L2 runs, so never infer a different grid
        // after synchronized depth arrives. `Empty` describes book coverage,
        // not the tape: its opening executions can precede this inference and
        // the native-tape path retains those exact facts in `apply_auto_base`.
        if !self.auto_base
            || self.venue_price_step.is_some()
            || !matches!(self.history.status(), HistoryStatus::Empty)
        {
            return;
        }
        // A book's mid would be the better number, but installing the snapshot that
        // carries one ends `Empty`, so a chart with a book has already returned.
        // `self.reference_price` goes first for the one state between: a snapshot whose
        // levels were read just before `install_snapshot` refused it.
        let reference = self
            .reference_price
            .or_else(|| reference_price.and_then(|price| price.to_f64()));
        // `capture_base`'s labels name the instrument as the source, which is false
        // here where the step was inferred from prints; this log line records that.
        if let Some((base, _)) = capture_base(Some(step), reference) {
            self.apply_auto_base(base, "tape_price_grid");
        }
    }
}
