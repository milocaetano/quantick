//! The deepest drawdown of a realized-equity walk, for every report.

use rust_decimal::Decimal;

/// The deepest fall of `curve` below its running peak, as `(peak index,
/// trough index, depth)`; `None` when it never drew down.
///
/// `curve` is `E_0..E_n` with `E_0 = 0`, the equity before the first close.
/// Only a strictly higher value moves the peak and only a strictly deeper
/// fall replaces the one kept, so ties stay with the first.
#[must_use]
pub fn deepest_drawdown(curve: &[Decimal]) -> Option<(usize, usize, Decimal)> {
    let (mut peak, mut peak_at) = (Decimal::ZERO, 0);
    let mut deepest = None;
    for (k, &equity) in curve.iter().enumerate() {
        if equity > peak {
            (peak, peak_at) = (equity, k);
        }
        let depth = peak.saturating_sub(equity);
        if depth > deepest.map_or(Decimal::ZERO, |(_, _, depth)| depth) {
            deepest = Some((peak_at, k, depth));
        }
    }
    deepest
}

#[cfg(test)]
#[path = "drawdown_tests.rs"]
mod drawdown_tests;
