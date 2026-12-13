//! Historical candle → engine [`Bar`] mapping.
//!
//! MetaTrader's `CopyRates` is the only way to see further back than the tick
//! window, and what it returns is a candle, not a tape. Three things the engine
//! expects from a [`Bar`] are therefore not available, and each gets a stated
//! policy rather than a plausible-looking value:
//!
//! - **No aggressor split.** The terminal reports one volume per candle and
//!   nothing about who crossed the spread. Both sides carry half of it, which
//!   keeps [`Bar::volume`] exact and makes [`Bar::delta`] identically zero.
//!   Zero here means *not measured* — never "measured, and found balanced".
//!   Anything reading delta off these bars would be reading an artefact of the
//!   representation, and [`RateStats::mapped`] is what says how many bars are
//!   in that category.
//! - **No trade count.** `trade_count` is 0, meaning "not reported". It cannot
//!   be confused with "no trades happened": a candle with no activity is not
//!   emitted at all.
//! - **Bucket times, not trade times.** `open_time` is the interval's start and
//!   `close_time` its last millisecond — the span the candle *covers*. An
//!   engine bar built from trades stamps its first and last print instead, so
//!   its times sit strictly inside its bucket. The two series meet at a seam,
//!   and pretending otherwise would misplace every candle by up to an interval.
//!
//! Timestamps arrive in server wall time like every other MT5 timestamp and are
//! converted with the same bridge-declared offset the tick mapper uses.
//!
//! Pure and synchronous: no I/O, no clocks — same rows in, same bars out.

use rust_decimal::Decimal;
use std::str::FromStr as _;

use quantick_engine::Bar;

use crate::protocol::RateRow;

/// What a block of candles produced, and what it cost.
///
/// Kept per session so a chart that looks short can be explained from the log
/// rather than guessed at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RateStats {
    /// Candles mapped into bars.
    pub mapped: u64,
    /// Rows dropped because they could not be read as a candle: a price that
    /// is not a number, a non-positive price, or a high below its own low.
    pub dropped_unreadable: u64,
    /// Rows the venue itself reported as empty (no volume).
    ///
    /// Dropped rather than emitted, following the engine's empty-interval rule:
    /// a bar with a carried-forward price would fabricate a price for a moment
    /// that had no trading, and the gap left behind is the honest record.
    pub dropped_empty: u64,
}

impl RateStats {
    /// Log one line summarising a completed block.
    pub fn log_summary(&self, symbol: &str, interval_ms: i64) {
        tracing::info!(
            target: "quantick::feed",
            schema_version = 1_u8,
            event_code = "MT5_RATES_SUMMARY",
            symbol = %symbol,
            interval_ms,
            mapped = self.mapped,
            dropped_unreadable = self.dropped_unreadable,
            dropped_empty = self.dropped_empty,
            "historical candle block mapped"
        );
    }
}

/// Maps wire candles to engine bars for one session.
#[derive(Debug, Clone)]
pub struct RateMapper {
    interval_ms: i64,
    offset_ms: i64,
    /// Running tally of what this mapper did.
    pub stats: RateStats,
}

impl RateMapper {
    /// A mapper for candles covering `interval_ms`, stamped in a server clock
    /// `server_utc_offset_s` seconds away from UTC.
    #[must_use]
    pub fn new(interval_ms: i64, server_utc_offset_s: i64) -> Self {
        Self {
            interval_ms,
            offset_ms: server_utc_offset_s.saturating_mul(1000),
            stats: RateStats::default(),
        }
    }

    /// Map one wire row, or `None` when it is unreadable or empty (both
    /// counted in [`stats`](Self::stats)).
    #[must_use]
    pub fn map(&mut self, row: &RateRow) -> Option<Bar> {
        let RateRow(time_ms, open, high, low, close, volume) = row;
        let Some((open, high, low, close)) = read_prices(open, high, low, close) else {
            self.stats.dropped_unreadable = self.stats.dropped_unreadable.saturating_add(1);
            return None;
        };
        let Ok(volume) = Decimal::from_str(volume) else {
            self.stats.dropped_unreadable = self.stats.dropped_unreadable.saturating_add(1);
            return None;
        };
        if volume <= Decimal::ZERO {
            self.stats.dropped_empty = self.stats.dropped_empty.saturating_add(1);
            return None;
        }

        let open_time = time_ms.saturating_sub(self.offset_ms);
        // The bucket's last millisecond, so consecutive candles never share a
        // timestamp. `interval_ms - 1` is computed on the interval rather than
        // by subtracting from the sum, which would go backwards past i64::MAX.
        let close_time = open_time.saturating_add(self.interval_ms.saturating_sub(1));
        // Half each side. Exact for any volume a venue reports: a Decimal
        // carries 28 significant digits and halving costs at most one.
        let half = volume / Decimal::TWO;
        self.stats.mapped = self.stats.mapped.saturating_add(1);
        Some(Bar {
            open_time,
            close_time,
            open,
            high,
            low,
            close,
            buy_volume: half,
            sell_volume: half,
            // Not reported by the terminal. Never confusable with "no trades":
            // an empty candle is dropped above rather than mapped to zero.
            trade_count: 0,
        })
    }
}

/// Parse the four prices, rejecting anything that is not a coherent candle.
fn read_prices(
    open: &str,
    high: &str,
    low: &str,
    close: &str,
) -> Option<(Decimal, Decimal, Decimal, Decimal)> {
    let open = Decimal::from_str(open).ok()?;
    let high = Decimal::from_str(high).ok()?;
    let low = Decimal::from_str(low).ok()?;
    let close = Decimal::from_str(close).ok()?;
    // A traded instrument has no non-positive price, and a high below its own
    // low is not a candle at all. Both mean the row is corrupt; charting it
    // would put a spike on the screen that no market ever printed.
    if open <= Decimal::ZERO || high <= Decimal::ZERO || low <= Decimal::ZERO {
        return None;
    }
    if high < low || open > high || open < low || close > high || close < low {
        return None;
    }
    Some((open, high, low, close))
}

#[cfg(test)]
#[path = "rates_tests.rs"]
mod rates_tests;
