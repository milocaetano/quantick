//! Incremental `ta.*` kernels.
//!
//! Every kernel is a small `Clone` struct advanced one bar at a time:
//! `push(x) -> f64`, O(1) per bar. No kernel re-scans its window on push:
//! `sma` keeps a running sum plus a ring of the last `len` inputs.
//!
//! - **`Clone` is cheap, not free**: a windowed kernel owns a `Vec<f64>` of
//!   `len` (a preview snapshot of `ta.sma(close, 200)` copies 1.6 KB).
//! - **A running sum carries its whole history**: a kernel replayed from a
//!   different starting bar can differ in the last ulps from one fed the full
//!   stream. Determinism holds for a *given* sequence of pushes.
//!
//! # Semantics (ours, documented — TradingView parity is a non-goal)
//!
//! - **Warmup**: `sma` returns `na` (NaN) until `len` inputs have been seen;
//!   `ema` seeds with the SMA of the first `len` values.
//! - **NaN, `sma`**: a NaN input occupies its window slot and the result is
//!   NaN while any NaN remains in the window; once it slides out, values
//!   resume (the running sum substitutes 0.0 and gates on a NaN count, so
//!   recovery is exact).
//! - **NaN, `ema`**: a NaN input returns NaN and leaves the state unchanged
//!   (skip-and-hold) instead of poisoning every future bar.

mod smooth;

pub use smooth::{Ema, Sma};

/// Ring of the last `len` inputs with NaN bookkeeping, the chassis of
/// a windowed kernel; the NaN count gates output without a re-scan.
#[derive(Debug, Clone)]
pub(crate) struct Window {
    buf: Vec<f64>,
    /// Next write position; when the window is full this is also the oldest
    /// element's slot.
    head: usize,
    filled: usize,
    nan_in_window: usize,
}

impl Window {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    pub(crate) fn new(len: usize) -> Self {
        assert!(len >= 1, "window length must be >= 1, got {len}");
        Self {
            buf: vec![0.0; len],
            head: 0,
            filled: 0,
            nan_in_window: 0,
        }
    }

    /// Push `x`, returning the value it evicted once the window is full.
    pub(crate) fn push(&mut self, x: f64) -> Option<f64> {
        let evicted = if self.filled == self.buf.len() {
            Some(self.buf[self.head])
        } else {
            self.filled += 1;
            None
        };
        if evicted.is_some_and(f64::is_nan) {
            self.nan_in_window -= 1;
        }
        if x.is_nan() {
            self.nan_in_window += 1;
        }
        self.buf[self.head] = x;
        self.head = (self.head + 1) % self.buf.len();
        evicted
    }

    pub(crate) fn is_full(&self) -> bool {
        self.filled == self.buf.len()
    }

    pub(crate) fn has_nan(&self) -> bool {
        self.nan_in_window > 0
    }

    pub(crate) fn capacity(&self) -> usize {
        self.buf.len()
    }
}

/// NaN → 0.0, the substitution windowed running sums use internally (output
/// is gated on the NaN count, so the substitute never leaks).
pub(crate) fn zero_if_nan(x: f64) -> f64 {
    if x.is_nan() { 0.0 } else { x }
}

#[cfg(test)]
mod mod_tests;
