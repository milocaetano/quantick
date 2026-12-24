//! Smoothing kernels: `ta.sma` and `ta.ema`.

use super::{Window, zero_if_nan};

/// `ta.sma(src, len)` — arithmetic mean of the last `len` inputs.
#[derive(Debug, Clone)]
pub struct Sma {
    window: Window,
    sum: f64,
}

impl Sma {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            window: Window::new(len),
            sum: 0.0,
        }
    }

    /// Advance one bar; returns the mean, or NaN during warmup / while a NaN
    /// input remains in the window.
    pub fn push(&mut self, x: f64) -> f64 {
        if let Some(evicted) = self.window.push(x) {
            self.sum -= zero_if_nan(evicted);
        }
        self.sum += zero_if_nan(x);
        if self.window.is_full() && !self.window.has_nan() {
            self.sum / self.window.capacity() as f64
        } else {
            f64::NAN
        }
    }
}

/// `ta.ema(src, len)` — exponential moving average, `α = 2 / (len + 1)`,
/// seed = SMA of the first `len` values (our documented seed; TradingView
/// parity is a non-goal), NaN until seeded. A NaN input returns NaN and
/// leaves the state untouched.
#[derive(Debug, Clone)]
pub struct Ema {
    alpha: f64,
    len: usize,
    seed_sum: f64,
    seed_count: usize,
    /// NaN until seeded.
    value: f64,
}

impl Ema {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        assert!(len >= 1, "smoothing length must be >= 1, got {len}");
        Self {
            alpha: 2.0 / (len as f64 + 1.0),
            len,
            seed_sum: 0.0,
            seed_count: 0,
            value: f64::NAN,
        }
    }

    /// Advance one bar (see [`Ema`] for the seed and NaN rules).
    pub fn push(&mut self, x: f64) -> f64 {
        if x.is_nan() {
            return f64::NAN;
        }
        if self.value.is_nan() {
            self.seed_sum += x;
            self.seed_count += 1;
            if self.seed_count == self.len {
                self.value = self.seed_sum / self.len as f64;
            }
            return self.value;
        }
        self.value = self.alpha * x + (1.0 - self.alpha) * self.value;
        self.value
    }
}

#[cfg(test)]
#[path = "smooth_tests.rs"]
mod smooth_tests;
