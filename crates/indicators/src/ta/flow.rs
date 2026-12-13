//! Momentum / flow kernels: `ta.cum`, `ta.change`, `ta.mom`, `ta.rsi`,
//! `ta.tr`, `ta.atr`, `ta.crossover`, `ta.crossunder`, `ta.cross`.

use super::Window;
use super::smooth::Rma;

/// `ta.cum(src)` — running sum from the first bar, no warmup. NaN poisons
/// the total permanently (the host's `cvd` never sees one: deltas are never NaN).
#[derive(Debug, Clone)]
pub struct Cum {
    sum: f64,
}

impl Cum {
    #[must_use]
    pub fn new() -> Self {
        Self { sum: 0.0 }
    }

    /// Advance one bar; returns the total including `x`.
    pub fn push(&mut self, x: f64) -> f64 {
        self.sum += x;
        self.sum
    }
}

impl Default for Cum {
    fn default() -> Self {
        Self::new()
    }
}

/// `ta.change(src, n)` — `src − src[n]` (default `n = 1`); NaN until `n + 1`
/// inputs have been seen. NaN inputs propagate naturally through the
/// subtraction.
#[derive(Debug, Clone)]
pub struct Change {
    window: Window,
}

impl Change {
    /// # Panics
    ///
    /// Panics if `n == 0` (`src − src[0]` is identically zero).
    #[must_use]
    pub fn new(n: usize) -> Self {
        assert!(n >= 1, "change lookback must be >= 1, got {n}");
        Self {
            window: Window::new(n + 1),
        }
    }

    /// Advance one bar; returns `x − x[n]`.
    pub fn push(&mut self, x: f64) -> f64 {
        self.window.push(x);
        match self.window.oldest() {
            Some(old) => x - old,
            None => f64::NAN,
        }
    }
}

/// `ta.mom(src, len)` — momentum is exactly `change(src, len)`.
pub type Mom = Change;

/// `ta.rsi(src, len)` — `100 − 100 / (1 + rma(up, len) / rma(down, len))`
/// over the bar-to-bar changes of `src`.
///
/// Edge values fall out of IEEE arithmetic: all gains → 100, all losses → 0,
/// a fully flat window → NaN (0/0).
#[derive(Debug, Clone)]
pub struct Rsi {
    prev: f64,
    up: Rma,
    down: Rma,
}

impl Rsi {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            prev: f64::NAN,
            up: Rma::new(len),
            down: Rma::new(len),
        }
    }

    /// Advance one bar; NaN until `len + 1` inputs seeded the smoothers.
    /// A NaN input returns NaN and holds all state (the recursive-kernel
    /// rule).
    pub fn push(&mut self, x: f64) -> f64 {
        if x.is_nan() {
            return f64::NAN;
        }
        if self.prev.is_nan() {
            self.prev = x;
            return f64::NAN;
        }
        let chg = x - self.prev;
        self.prev = x;
        let up = self.up.push(chg.max(0.0));
        let down = self.down.push((-chg).max(0.0));
        100.0 - 100.0 / (1.0 + up / down)
    }
}

/// `ta.tr(handle_na)` — true range:
/// `max(high − low, |high − close[1]|, |low − close[1]|)`.
///
/// On the first bar there is no previous close; `handle_na = true` degrades
/// honestly to `high − low`, `false` reports NaN.
#[derive(Debug, Clone)]
pub struct Tr {
    prev_close: f64,
    handle_na: bool,
}

impl Tr {
    /// `handle_na` chooses the first-bar behavior (see type docs).
    #[must_use]
    pub fn new(handle_na: bool) -> Self {
        Self {
            prev_close: f64::NAN,
            handle_na,
        }
    }

    pub fn push(&mut self, high: f64, low: f64, close: f64) -> f64 {
        let result = if self.prev_close.is_nan() {
            if self.handle_na { high - low } else { f64::NAN }
        } else {
            (high - low)
                .max((high - self.prev_close).abs())
                .max((low - self.prev_close).abs())
        };
        // A NaN close holds the previous close rather than erasing it —
        // the recursive-kernel skip-and-hold rule.
        if !close.is_nan() {
            self.prev_close = close;
        }
        result
    }
}

/// `ta.atr(len)` — `rma(tr(true), len)`.
#[derive(Debug, Clone)]
pub struct Atr {
    tr: Tr,
    rma: Rma,
}

impl Atr {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            tr: Tr::new(true),
            rma: Rma::new(len),
        }
    }

    pub fn push(&mut self, high: f64, low: f64, close: f64) -> f64 {
        let tr = self.tr.push(high, low, close);
        self.rma.push(tr)
    }
}

/// `ta.crossover(a, b)` — true when `a > b` on this bar and `a <= b` on the
/// previous one. Any NaN involved compares false (IEEE), which is Pine's
/// rule too.
#[derive(Debug, Clone)]
pub struct CrossOver {
    prev_a: f64,
    prev_b: f64,
}

impl CrossOver {
    /// Fresh state: the first bar can never signal (no previous values).
    #[must_use]
    pub fn new() -> Self {
        Self {
            prev_a: f64::NAN,
            prev_b: f64::NAN,
        }
    }

    pub fn push(&mut self, a: f64, b: f64) -> bool {
        let fired = a > b && self.prev_a <= self.prev_b;
        self.prev_a = a;
        self.prev_b = b;
        fired
    }
}

impl Default for CrossOver {
    fn default() -> Self {
        Self::new()
    }
}

/// `ta.crossunder(a, b)` — true when `a < b` on this bar and `a >= b` on the
/// previous one. NaN rules as in [`CrossOver`].
#[derive(Debug, Clone)]
pub struct CrossUnder {
    prev_a: f64,
    prev_b: f64,
}

impl CrossUnder {
    /// Fresh state: the first bar can never signal.
    #[must_use]
    pub fn new() -> Self {
        Self {
            prev_a: f64::NAN,
            prev_b: f64::NAN,
        }
    }

    pub fn push(&mut self, a: f64, b: f64) -> bool {
        let fired = a < b && self.prev_a >= self.prev_b;
        self.prev_a = a;
        self.prev_b = b;
        fired
    }
}

impl Default for CrossUnder {
    fn default() -> Self {
        Self::new()
    }
}

/// `ta.cross(a, b)` — true when the series crossed in either direction this
/// bar. NaN rules as in [`CrossOver`].
#[derive(Debug, Clone)]
pub struct Cross {
    over: CrossOver,
    under: CrossUnder,
}

impl Cross {
    /// Fresh state: the first bar can never signal.
    #[must_use]
    pub fn new() -> Self {
        Self {
            over: CrossOver::new(),
            under: CrossUnder::new(),
        }
    }

    pub fn push(&mut self, a: f64, b: f64) -> bool {
        // Both sub-kernels must advance every bar; `|` (not `||`) keeps the
        // second from being short-circuited into stale state.
        self.over.push(a, b) | self.under.push(a, b)
    }
}

impl Default for Cross {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod flow_tests;
