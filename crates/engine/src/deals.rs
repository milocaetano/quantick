//! Deal bars: close a bar every `N` exchange deals, estimating per-print deals between venue readings.
//! Bars close on session multiples of `N`; prints with no usable reading or rate are uncounted, never guessed.
//! A reading falling by over half is a session rollover that closes the forming bar.
//! The estimate uses only what came before each print, so live and rebuild order cut identical
//! bars; a sample older than the newest is ignored.

use std::collections::VecDeque;

use rust_decimal::Decimal;

use crate::builder::LatePrints;
use crate::{Bar, BarBuilder, BarBuilderDiagnostics, BarProgress, DealCounterInput, Trade};

/// How long a reading holds for the prints after it. Ten minutes under one reading means the
/// counter stopped or the app was away, so a print further behind is uncounted, not credited a
/// stale rate.
pub const READING_MAX_AGE_MS: i64 = 600_000;

/// One reading of the venue's session deal counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DealSample {
    /// When the reading was taken, epoch ms on the tape's own clock (the prints' clock).
    pub time_ms: i64,
    /// Deals the venue had counted for the session at that instant.
    pub session_deals: u64,
}

/// Builds deal bars: one closed [`Bar`] per `N` venue deals (module doc).
/// Feed samples and prints in time order; a sample may precede or follow the prints it stamps.
#[derive(Debug, Clone)]
pub struct DealBarBuilder {
    n: u64,
    /// Samples not yet joined to a print, ascending by time.
    pending: VecDeque<DealSample>,
    /// The newest sample accepted, joined or not; the monotonicity guard.
    newest: Option<DealSample>,
    /// The newest reading in force: the venue's exact total and when it was taken.
    reading: Option<DealSample>,
    /// Deals per contract over the last completed window; none until one completes.
    rate: Option<Decimal>,
    /// Contracts printed since the reading in force: the divisor of the next rate.
    window_volume: Decimal,
    /// The running total: the reading in force plus deals estimated since. Re-anchored per reading.
    total: Decimal,
    /// The counter value that closes the forming bar.
    next_boundary: u64,
    /// The running total when the forming bar opened; progress counts from here.
    bar_opened_at: Decimal,
    /// Whether a print was credited deals since the reading in force (a bar was forming).
    window_counted: bool,
    /// Whether a print since the reading fell beyond its max age: its deals are in the next
    /// delta but its contracts are not in the divisor, so that window sets no rate.
    window_had_uncounted: bool,
    /// A rollover print's bar whose estimate already reached the multiple closes on the next push.
    close_next: bool,
    /// After the forming bar closes, skip multiples an empty or uncounted stretch crossed.
    skip_catch_up: bool,
    current: Option<Bar>,
    uncounted: u64,
    late_prints: LatePrints,
}

impl DealBarBuilder {
    /// Create a builder that closes a bar every `n` deals. Panics if `n == 0`.
    #[must_use]
    pub fn new(n: u64) -> Self {
        assert!(n >= 1, "deal bar size N must be >= 1, got {n}");
        Self {
            n,
            pending: VecDeque::new(),
            newest: None,
            reading: None,
            rate: None,
            window_volume: Decimal::ZERO,
            total: Decimal::ZERO,
            next_boundary: 0,
            bar_opened_at: Decimal::ZERO,
            window_counted: false,
            window_had_uncounted: false,
            close_next: false,
            skip_catch_up: false,
            current: None,
            uncounted: 0,
            late_prints: LatePrints::default(),
        }
    }

    /// The configured bar size (deals per bar).
    #[must_use]
    pub fn size(&self) -> u64 {
        self.n
    }

    /// The venue's newest reading joined to the prints, once any print was counted.
    #[must_use]
    pub fn reading(&self) -> Option<u64> {
        self.reading.map(|sample| sample.session_deals)
    }

    /// Deals per contract over the last completed window, once one has.
    #[must_use]
    pub fn rate(&self) -> Option<Decimal> {
        self.rate
    }

    /// Hand this builder one venue reading; type-erased consumers use
    /// [`BarBuilder::deal_counter_input`].
    pub fn observe_deals(&mut self, sample: DealSample) {
        DealCounterInput::observe(self, sample);
    }

    #[must_use]
    pub fn uncounted_trades(&self) -> u64 {
        self.uncounted
    }

    /// The first multiple of `n` strictly above `reading`.
    fn boundary_above(&self, reading: u64) -> u64 {
        (reading / self.n).saturating_add(1).saturating_mul(self.n)
    }

    /// Join every pending sample strictly before `time_ms` into the reading. Returns a closed bar
    /// when a rollover ended the forming one.
    fn advance_to(&mut self, time_ms: i64) -> Option<Bar> {
        let mut closed = None;
        while let Some(sample) = self.pending.front().copied() {
            if sample.time_ms >= time_ms {
                break;
            }
            self.pending.pop_front();
            let deals = sample.session_deals;
            match self.reading.map(|r| r.session_deals) {
                None => {
                    self.next_boundary = self.boundary_above(deals);
                }
                // Lower by more than half: the venue restarted its count, so the bar forming under the old
                // count ends here. A smaller dip is a late poll answer, not a restart. The rate carries over.
                Some(current) if deals.saturating_mul(2) < current => {
                    if let Some(bar) = self.current.take() {
                        closed = Some(bar);
                    }
                    self.close_next = false;
                    self.skip_catch_up = false;
                    self.next_boundary = self.boundary_above(deals);
                }
                // A smaller dip is a late poll answer, not a window: nothing changes.
                Some(current) if deals < current => continue,
                // An unchanged reading is a reconnect re-emitting: not a window, but the age the later prints are
                // judged by restarts here, or a long halt would leave every print uncounted.
                Some(current) if deals == current => {
                    self.reading = Some(sample);
                    continue;
                }
                Some(current) => {
                    // A completed window: its exact deals over its contracts is the next rate, unless a print of it
                    // fell beyond a reading's age (deals in the delta, contracts not: inflated) or had no volume.
                    if self.window_volume > Decimal::ZERO && !self.window_had_uncounted {
                        self.rate = Some(Decimal::from(deals - current) / self.window_volume);
                    }
                    // A multiple crossed with no print credited has no bar to close: the count moves on. Otherwise
                    // the boundary stands: a missed multiple closes on the next print, an early-closed one is not
                    // cut twice.
                    let counted_window = self.window_counted && !self.window_had_uncounted;
                    if !counted_window && deals >= self.next_boundary {
                        if self.current.is_none() {
                            self.next_boundary = self.boundary_above(deals);
                        } else {
                            // A bar forming from before the empty stretch closes at its multiple on the next print; the
                            // count then moves on rather than catching every multiple up.
                            self.skip_catch_up = true;
                        }
                    }
                }
            }
            self.reading = Some(sample);
            self.total = Decimal::from(deals);
            self.window_volume = Decimal::ZERO;
            self.window_counted = false;
            self.window_had_uncounted = false;
        }
        closed
    }

    /// Whether the running total has reached the boundary (estimate or reading crossed a multiple).
    fn crossed_boundary(&self) -> bool {
        self.total >= Decimal::from(self.next_boundary)
    }

    /// The boundary after a close is always the next multiple, or the bar count drifts below the
    /// venue's. A total two or more multiples ahead gives each multiple a bar, one per print.
    fn boundary_after_close(&mut self) -> u64 {
        if self.skip_catch_up {
            self.skip_catch_up = false;
            let floor: u64 = self
                .total
                .max(Decimal::ZERO)
                .trunc()
                .try_into()
                .unwrap_or(u64::MAX);
            return self.boundary_above(floor);
        }
        self.next_boundary.saturating_add(self.n)
    }
}

impl BarBuilder for DealBarBuilder {
    fn push(&mut self, trade: &Trade) -> Option<Bar> {
        self.late_prints.observe(trade.timestamp_ms);
        // A rollover, or a rollover print's bar that reached its multiple, can close a bar before this
        // print is placed; the print then opens the next. At most one bar closes per print.
        let mut rolled = self.advance_to(trade.timestamp_ms);
        if rolled.is_none() && self.close_next {
            self.close_next = false;
            rolled = self.current.take();
        }
        let Some(reading) = self.reading else {
            self.uncounted = self.uncounted.saturating_add(1);
            return rolled;
        };
        // Counter silence: a print too far behind the reading has no count, and says so.
        if trade.timestamp_ms.saturating_sub(reading.time_ms) > READING_MAX_AGE_MS {
            self.uncounted = self.uncounted.saturating_add(1);
            self.window_had_uncounted = true;
            return rolled;
        }
        self.window_volume += trade.quantity;
        let Some(rate) = self.rate else {
            // No window has completed yet, so no rate: counted from the next reading.
            self.uncounted = self.uncounted.saturating_add(1);
            return rolled;
        };
        self.total += trade.quantity * rate;
        self.window_counted = true;
        if rolled.is_some() {
            self.current = Some(Bar::opened_by(trade));
            self.bar_opened_at = self.total - trade.quantity * rate;
            if self.crossed_boundary() {
                // This print's estimate reached the multiple: its bar closes on the next push.
                self.next_boundary = self.boundary_after_close();
                self.close_next = true;
            }
            return rolled;
        }
        match self.current.as_mut() {
            Some(bar) => bar.extend(trade),
            None => {
                self.current = Some(Bar::opened_by(trade));
                self.bar_opened_at = self.total - trade.quantity * rate;
            }
        }
        if self.crossed_boundary() {
            self.next_boundary = self.boundary_after_close();
            return self.current.take();
        }
        None
    }

    fn push_into(&mut self, trade: &Trade, closed: &mut Vec<Bar>) -> usize {
        closed.extend(self.push(trade));
        0
    }

    fn partial(&self) -> Option<&Bar> {
        self.current.as_ref()
    }

    fn progress(&self) -> Option<BarProgress> {
        self.reading?;
        // From where the forming bar opened, never past a bar: while catching up, the total stands
        // several bars ahead, and a countdown past its end would read as reached.
        let floor = if self.current.is_some() {
            self.bar_opened_at
        } else {
            Decimal::from(self.next_boundary.saturating_sub(self.n))
        };
        let target = Decimal::from(self.n);
        Some(BarProgress {
            done: (self.total - floor).clamp(Decimal::ZERO, target),
            target,
        })
    }

    fn deal_counter_input(&mut self) -> Option<&mut dyn DealCounterInput> {
        Some(self)
    }

    fn diagnostics(&self) -> BarBuilderDiagnostics {
        BarBuilderDiagnostics {
            uncounted_trades: self.uncounted,
            late_prints: self.late_prints.count(),
            ..BarBuilderDiagnostics::default()
        }
    }
}

impl DealCounterInput for DealBarBuilder {
    fn observe(&mut self, sample: DealSample) {
        if let Some(newest) = self.newest
            && sample.time_ms < newest.time_ms
        {
            return;
        }
        self.newest = Some(sample);
        self.pending.push_back(sample);
    }
}

#[cfg(test)]
#[path = "deals_tests.rs"]
mod deals_tests;
