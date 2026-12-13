//! Windowed lookback kernels: `ta.highest`, `ta.lowest`, `ta.highestbars`,
//! `ta.lowestbars`, `ta.stdev`, `math.sum`, `ta.valuewhen`, `ta.barssince`.

use std::collections::VecDeque;

use super::{Window, zero_if_nan};

/// Shared engine of the four extreme kernels: a monotonic deque of
/// `(push index, value)` pairs, the classic O(1)-amortized sliding-window
/// max/min. The deque holds candidates in decreasing (max) or increasing
/// (min) order; the front is always the current extreme. Ties keep the most
/// recent occurrence (our documented choice for `*bars` offsets).
#[derive(Debug, Clone)]
struct ExtremeCore {
    window: Window,
    deque: VecDeque<(u64, f64)>,
    seen: u64,
    /// true = track the maximum, false = the minimum.
    is_max: bool,
}

impl ExtremeCore {
    fn new(len: usize, is_max: bool) -> Self {
        Self {
            window: Window::new(len),
            // `len + 1`: a push appends before the out-of-window entry is
            // popped, so the deque can transiently hold one more than the window.
            deque: VecDeque::with_capacity(len + 1),
            seen: 0,
            is_max,
        }
    }

    /// Advance one bar; `Some((index, value))` of the extreme when the window
    /// is full and NaN-free, else `None`.
    fn push(&mut self, x: f64) -> Option<(u64, f64)> {
        let i = self.seen;
        self.seen += 1;
        self.window.push(x);

        // NaN is never a candidate; it still occupies a window slot, and the
        // window's NaN count gates the output below.
        if !x.is_nan() {
            while let Some(&(_, v)) = self.deque.back() {
                let dominated = if self.is_max { v <= x } else { v >= x };
                if dominated {
                    self.deque.pop_back();
                } else {
                    break;
                }
            }
            self.deque.push_back((i, x));
        }

        // Drop candidates that slid out of the lookback.
        let min_index = (i + 1).saturating_sub(self.window.capacity() as u64);
        while let Some(&(j, _)) = self.deque.front() {
            if j < min_index {
                self.deque.pop_front();
            } else {
                break;
            }
        }

        if self.window.is_full() && !self.window.has_nan() {
            self.deque.front().copied()
        } else {
            None
        }
    }

    /// Offset from the current bar to the extreme: `0` when the current bar
    /// is the extreme, negative otherwise (Pine's `*bars` convention).
    fn offset(&self, extreme_index: u64) -> f64 {
        // seen was already advanced; current bar index is seen - 1.
        -((self.seen - 1 - extreme_index) as f64)
    }
}

/// `ta.highest(src, len)` — highest of the last `len` values.
#[derive(Debug, Clone)]
pub struct Highest {
    core: ExtremeCore,
}

impl Highest {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            core: ExtremeCore::new(len, true),
        }
    }

    pub fn push(&mut self, x: f64) -> f64 {
        self.core.push(x).map_or(f64::NAN, |(_, v)| v)
    }
}

/// `ta.lowest(src, len)` — lowest of the last `len` values.
#[derive(Debug, Clone)]
pub struct Lowest {
    core: ExtremeCore,
}

impl Lowest {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            core: ExtremeCore::new(len, false),
        }
    }

    pub fn push(&mut self, x: f64) -> f64 {
        self.core.push(x).map_or(f64::NAN, |(_, v)| v)
    }
}

/// `ta.highestbars(src, len)` — negative offset to the highest value of the
/// last `len` bars (0 = the current bar; ties → the most recent).
#[derive(Debug, Clone)]
pub struct HighestBars {
    core: ExtremeCore,
}

impl HighestBars {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            core: ExtremeCore::new(len, true),
        }
    }

    pub fn push(&mut self, x: f64) -> f64 {
        match self.core.push(x) {
            Some((i, _)) => self.core.offset(i),
            None => f64::NAN,
        }
    }
}

/// `ta.lowestbars(src, len)` — negative offset to the lowest value of the
/// last `len` bars (0 = the current bar; ties → the most recent).
#[derive(Debug, Clone)]
pub struct LowestBars {
    core: ExtremeCore,
}

impl LowestBars {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            core: ExtremeCore::new(len, false),
        }
    }

    pub fn push(&mut self, x: f64) -> f64 {
        match self.core.push(x) {
            Some((i, _)) => self.core.offset(i),
            None => f64::NAN,
        }
    }
}

/// `ta.stdev(src, len)` — **population** standard deviation over the window
/// (divide by `len`, not `len − 1`; documented in the dialect reference).
///
/// Running sum and sum of squares are taken relative to an `offset` (the
/// first real input), so they stay at deviation scale: unshifted, a tight
/// spread around a 1e5 price loses its digits to cancellation in
/// `sum_sq/len − mean²`, and `.max(0.0)` would absorb real error.
#[derive(Debug, Clone)]
pub struct Stdev {
    window: Window,
    /// Shift applied to every accumulated value; NaN until the first real
    /// input sets it.
    offset: f64,
    sum: f64,
    sum_sq: f64,
}

impl Stdev {
    /// # Panics
    ///
    /// Panics if `len == 0`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            window: Window::new(len),
            offset: f64::NAN,
            sum: 0.0,
            sum_sq: 0.0,
        }
    }

    pub fn push(&mut self, x: f64) -> f64 {
        if self.offset.is_nan() && !x.is_nan() {
            self.offset = x;
        }
        // A NaN contributes 0.0 in shifted space on the way in and out, so it
        // cancels exactly even if the offset was unset when it went in; the
        // NaN-count gate keeps the substitute out of the output.
        let shifted = |v: f64| if v.is_nan() { 0.0 } else { v - self.offset };
        let clean = shifted(x);
        if let Some(evicted) = self.window.push(x) {
            let e = shifted(evicted);
            self.sum -= e;
            self.sum_sq -= e * e;
        }
        self.sum += clean;
        self.sum_sq += clean * clean;
        if self.window.is_full() && !self.window.has_nan() {
            let len = self.window.capacity() as f64;
            let mean = self.sum / len;
            let variance = (self.sum_sq / len - mean * mean).max(0.0);
            variance.sqrt()
        } else {
            f64::NAN
        }
    }
}

/// `math.sum(src, len)` — windowed sum.
#[derive(Debug, Clone)]
pub struct WindowSum {
    window: Window,
    sum: f64,
}

impl WindowSum {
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

    pub fn push(&mut self, x: f64) -> f64 {
        if let Some(evicted) = self.window.push(x) {
            self.sum -= zero_if_nan(evicted);
        }
        self.sum += zero_if_nan(x);
        if self.window.is_full() && !self.window.has_nan() {
            self.sum
        } else {
            f64::NAN
        }
    }
}

/// `ta.valuewhen(cond, src, occurrence)` — the value `src` had on the
/// `occurrence`-th most recent bar where `cond` was true (0 = the most
/// recent, which may be the current bar). NaN until that many occurrences
/// exist.
#[derive(Debug, Clone)]
pub struct ValueWhen {
    occurrence: usize,
    values: VecDeque<f64>,
}

impl ValueWhen {
    /// `occurrence` is 0-based, like Pine's.
    #[must_use]
    pub fn new(occurrence: usize) -> Self {
        Self {
            occurrence,
            values: VecDeque::with_capacity(occurrence + 1),
        }
    }

    /// Advance one bar with this bar's condition and source value.
    pub fn push(&mut self, cond: bool, src: f64) -> f64 {
        if cond {
            if self.values.len() == self.occurrence + 1 {
                self.values.pop_back();
            }
            self.values.push_front(src);
        }
        self.values
            .get(self.occurrence)
            .copied()
            .unwrap_or(f64::NAN)
    }
}

/// `ta.barssince(cond)` — bars since `cond` was last true (0 = true on the
/// current bar); NaN until the first occurrence.
#[derive(Debug, Clone)]
pub struct BarsSince {
    since: Option<u64>,
}

impl BarsSince {
    #[must_use]
    pub fn new() -> Self {
        Self { since: None }
    }

    /// Advance one bar with this bar's condition.
    pub fn push(&mut self, cond: bool) -> f64 {
        if cond {
            self.since = Some(0);
        } else if let Some(c) = self.since {
            self.since = Some(c + 1);
        }
        self.since.map_or(f64::NAN, |c| c as f64)
    }
}

impl Default for BarsSince {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod window_tests;
