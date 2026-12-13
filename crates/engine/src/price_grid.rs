//! The price grid a tape actually prints on: the largest step dividing the distance between any two
//! prices shown, as a running GCD. It only narrows; an off-grid print narrows it, never snapped or
//! rejected. One print, or only repeated prices, shows no distance and the answer stays [`None`].

use rust_decimal::Decimal;

/// How many distinct steps the tape has to show before the grid is reported. One step is weak
/// grounds (two prints ten apart on a five-tick instrument name ten). Too coarse costs detail, too
/// fine is the defect avoided; each narrowing costs a regroup, so a few prints are spent.
const STEPS_BEFORE_REPORTING: u32 = 8;

/// The largest price step consistent with every print observed so far; see the module docs.
/// Cheap for the per-trade path: one comparison, and Euclid only when a print is off the grid.
#[derive(Debug, Clone, Default)]
pub struct PriceGrid {
    /// The running GCD of the distances seen, once there has been one.
    step: Option<Decimal>,
    /// The previous print, to measure the next distance from.
    previous: Option<Decimal>,
    /// How many non-zero distances have been folded in.
    steps_seen: u32,
}

impl PriceGrid {
    /// A grid that has seen nothing and claims nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold one print's price in. The converged grid is order-independent; when it is first
    /// reported is not: evidence is the distance between consecutive prints, so
    /// [`steps_seen`](Self::steps_seen) counts distances, not prints.
    pub fn observe(&mut self, price: Decimal) {
        let Some(previous) = self.previous.replace(price) else {
            return;
        };
        let distance = (price - previous).abs();
        if distance.is_zero() {
            // The same price twice shows no distance, so it is no evidence
            // about the grid — not even weak evidence.
            return;
        }
        self.steps_seen = self.steps_seen.saturating_add(1);
        match self.step {
            // Settled case, nearly every live print: the distance is already a multiple of the
            // grid, so one modulo is the entire cost.
            Some(step) if distance.checked_rem(step).is_some_and(|r| r.is_zero()) => {}
            // Off the grid: the answer was too coarse. Normalized here, not on every read. A GCD
            // that cannot finish leaves the previous answer standing, never a finer one nothing
            // proved.
            Some(step) => {
                if let Some(narrowed) = gcd(step, distance) {
                    self.step = Some(narrowed.normalize());
                }
            }
            None => self.step = Some(distance.normalize()),
        }
    }

    /// The grid once the tape has shown enough to name one; [`None`] means the tape has not said.
    /// Already normalized (a half-point grid reads `0.5`); normalized where it changes, not per
    /// read.
    #[must_use]
    pub fn step(&self) -> Option<Decimal> {
        self.step
            .filter(|_| self.steps_seen >= STEPS_BEFORE_REPORTING)
    }

    /// How many distances have been folded in — what the answer rests on.
    #[must_use]
    pub fn steps_seen(&self) -> u32 {
        self.steps_seen
    }
}

/// Greatest common divisor of two positive decimals by Euclid, or [`None`] when `Decimal` cannot
/// finish (`checked_rem` fails or the step cap is hit). It must not invent a grid: the caller keeps
/// its previous answer.
fn gcd(a: Decimal, b: Decimal) -> Option<Decimal> {
    let (mut a, mut b) = if a >= b { (a, b) } else { (b, a) };
    for _ in 0..GCD_STEPS_CAP {
        if b.is_zero() {
            return Some(a);
        }
        let remainder = a.checked_rem(b)?;
        a = b;
        b = remainder;
    }
    None
}

/// What one print may spend on Euclid. Below the worst case for two full 28-digit mantissas (about
/// 134 steps): a real grid converges in a handful. Exceeding it keeps the previous answer, bounding
/// the per-trade cost.
const GCD_STEPS_CAP: u32 = 64;

#[cfg(test)]
#[path = "price_grid_tests.rs"]
mod price_grid_tests;
