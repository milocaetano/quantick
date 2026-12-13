//! Pivot kernels: `ta.pivothigh`, `ta.pivotlow`.
//!
//! A pivot high at bar `p` is a value strictly greater than the `left` bars
//! before it and the `right` bars after it. The kernel returns the pivot value
//! on the confirming bar, `right` bars after the pivot (which sits at
//! `bar_index − right`), and NaN everywhere else.

use super::Window;

/// Shared engine: a full window of `left + 1 + right` values; on each push
/// (window full, NaN-free) the candidate at distance `right` from the newest
/// is compared against everything else in the window.
#[derive(Debug, Clone)]
struct PivotCore {
    window: Window,
    values: Vec<f64>,
    /// Next write position in the circular `values` (mirrors the window).
    head: usize,
    /// Slots between the oldest window entry and the candidate; the right
    /// side is implied by the window length.
    left: usize,
    is_high: bool,
}

impl PivotCore {
    fn new(left: usize, right: usize, is_high: bool) -> Self {
        let len = left + 1 + right;
        Self {
            window: Window::new(len),
            values: vec![0.0; len],
            head: 0,
            left,
            is_high,
        }
    }

    fn push(&mut self, x: f64) -> f64 {
        self.window.push(x);
        self.values[self.head] = x;
        let len = self.values.len();
        self.head = (self.head + 1) % len;
        if !self.window.is_full() || self.window.has_nan() {
            return f64::NAN;
        }
        // `head` is the oldest slot now; the candidate is `right` before the
        // newest (head+len-1).
        let candidate_slot = (self.head + self.left) % len;
        let candidate = self.values[candidate_slot];
        for (slot, &value) in self.values.iter().enumerate() {
            if slot == candidate_slot {
                continue;
            }
            let beaten = if self.is_high {
                candidate > value
            } else {
                candidate < value
            };
            if !beaten {
                return f64::NAN;
            }
        }
        candidate
    }
}

/// `ta.pivothigh(src, left, right)` — the pivot value on its confirming bar,
/// NaN otherwise. Strict inequality: plateaus are not pivots.
#[derive(Debug, Clone)]
pub struct PivotHigh {
    core: PivotCore,
}

impl PivotHigh {
    /// # Panics
    ///
    /// Panics if `left + 1 + right` overflows.
    #[must_use]
    pub fn new(left: usize, right: usize) -> Self {
        Self {
            core: PivotCore::new(left, right, true),
        }
    }

    pub fn push(&mut self, x: f64) -> f64 {
        self.core.push(x)
    }
}

/// `ta.pivotlow(src, left, right)` — mirrored [`PivotHigh`].
#[derive(Debug, Clone)]
pub struct PivotLow {
    core: PivotCore,
}

impl PivotLow {
    /// See [`PivotHigh::new`].
    #[must_use]
    pub fn new(left: usize, right: usize) -> Self {
        Self {
            core: PivotCore::new(left, right, false),
        }
    }

    pub fn push(&mut self, x: f64) -> f64 {
        self.core.push(x)
    }
}

#[cfg(test)]
#[path = "pivot_tests.rs"]
mod pivot_tests;
