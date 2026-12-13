//! Smoothing kernels: `ta.sma`, `ta.ema`, `ta.rma`, `ta.wma`, `ta.vwma`.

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

    /// True while at least one input in the window is a non-zero number
    /// (counted exactly, unlike the running sum); [`Vwma`]'s volume gate.
    pub(crate) fn window_has_nonzero(&self) -> bool {
        self.window.has_nonzero()
    }
}

/// Shared engine of `ema`/`rma`: exponential smoothing seeded with the SMA of
/// the first `len` values (our documented seed; TradingView parity is a
/// non-goal). A NaN input returns NaN and leaves the state untouched.
#[derive(Debug, Clone)]
struct ExpSmooth {
    alpha: f64,
    len: usize,
    seed_sum: f64,
    seed_count: usize,
    /// NaN until seeded.
    value: f64,
}

impl ExpSmooth {
    fn new(len: usize, alpha: f64) -> Self {
        assert!(len >= 1, "smoothing length must be >= 1, got {len}");
        Self {
            alpha,
            len,
            seed_sum: 0.0,
            seed_count: 0,
            value: f64::NAN,
        }
    }

    fn push(&mut self, x: f64) -> f64 {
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

/// `ta.ema(src, len)` — exponential moving average, `α = 2 / (len + 1)`,
/// seed = SMA of the first `len` values, NaN until seeded.
#[derive(Debug, Clone)]
pub struct Ema {
    inner: ExpSmooth,
}

impl Ema {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            inner: ExpSmooth::new(len, 2.0 / (len as f64 + 1.0)),
        }
    }

    /// Advance one bar (see [`Ema`] for the seed and NaN rules).
    pub fn push(&mut self, x: f64) -> f64 {
        self.inner.push(x)
    }
}

/// `ta.rma(src, len)` — Wilder's smoothing, `α = 1 / len`, seed = SMA of the
/// first `len` values, NaN until seeded. The building block of `rsi`/`atr`.
#[derive(Debug, Clone)]
pub struct Rma {
    inner: ExpSmooth,
}

impl Rma {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            inner: ExpSmooth::new(len, 1.0 / len as f64),
        }
    }

    /// Advance one bar (see [`Rma`] for the seed and NaN rules).
    pub fn push(&mut self, x: f64) -> f64 {
        self.inner.push(x)
    }
}

/// `ta.wma(src, len)` — weighted moving average, linear weights `1..=len`,
/// newest heaviest.
///
/// Incremental via the classic recurrences (no window re-scan):
/// `numerator' = numerator - sum + len·x` once full, `sum' = sum - evicted + x`.
#[derive(Debug, Clone)]
pub struct Wma {
    window: Window,
    sum: f64,
    numerator: f64,
    weight_total: f64,
}

impl Wma {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            window: Window::new(len),
            sum: 0.0,
            numerator: 0.0,
            // 1 + 2 + … + len; small enough that f64 is exact.
            weight_total: (len * (len + 1) / 2) as f64,
        }
    }

    pub fn push(&mut self, x: f64) -> f64 {
        let clean = zero_if_nan(x);
        let evicted = self.window.push(x);
        match evicted {
            // Full window: every kept value's weight drops by one (− sum),
            // the evicted value's weight-1 contribution left with it, and the
            // newcomer enters at the top weight.
            Some(e) => {
                let sum_before = self.sum;
                self.numerator =
                    self.numerator - sum_before + self.window.capacity() as f64 * clean;
                self.sum = sum_before - zero_if_nan(e) + clean;
            }
            // Warmup: existing values keep their weights (oldest = 1); the
            // newcomer takes the next weight up.
            None => {
                self.numerator += self.window.filled() as f64 * clean;
                self.sum += clean;
            }
        }
        if self.window.is_full() && !self.window.has_nan() {
            self.numerator / self.weight_total
        } else {
            f64::NAN
        }
    }
}

/// `ta.vwma(src, volume, len)` — volume-weighted moving average:
/// `sma(src·volume, len) / sma(volume, len)`. A window with no volume reads
/// NaN, not IEEE's ±inf.
#[derive(Debug, Clone)]
pub struct Vwma {
    weighted: Sma,
    volume: Sma,
}

impl Vwma {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            weighted: Sma::new(len),
            volume: Sma::new(len),
        }
    }

    /// Advance one bar with the bar's source value and volume.
    pub fn push(&mut self, src: f64, volume: f64) -> f64 {
        let num = self.weighted.push(src * volume);
        let den = self.volume.push(volume);
        // Gate on the input count, not `den == 0.0`: zero volumes leave a
        // rounding residue, and a ratio of residues is a price out of nothing.
        if self.volume.window_has_nonzero() {
            num / den
        } else {
            f64::NAN
        }
    }
}

#[cfg(test)]
#[path = "smooth_tests.rs"]
mod smooth_tests;
