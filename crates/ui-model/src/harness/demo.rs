//! The synthetic venue prefix the demo stagers sit in front of the tape, and
//! when the venue-history scene stages it.
//!
//! One deterministic generator, shared by every stager that needs a prefix: a
//! second one would be a second history to keep honest. The host delivers the
//! bars through the very path a feed's reply takes; this module only decides
//! what they are and whether the chart is ready for them.

use quantick_engine::Bar;
use quantick_sources::ohlcv::{OHLCV_BASE_INTERVAL_MS, OhlcvSlice};
use rust_decimal::Decimal;

use super::VenueHistoryDemo;

/// Candles the venue-history scene installs: enough for the seam and the
/// divider to read, few enough to stay one screenful of context.
pub const DEMO_PREFIX_CANDLES: i64 = 90;

/// Engine bars the venue-history scene waits for: a seam needs both sides.
pub const DEMO_PREFIX_MIN_BARS: usize = 12;

impl VenueHistoryDemo {
    /// How many candles to deliver, and in which slice, once the chart holds
    /// `bars` engine bars; `None` keeps the hook armed for a later frame.
    ///
    /// `Partial` stops one slice short: the prefix is installed and the run is
    /// left open, which is the mid-load frame progressive delivery exists to
    /// produce and the one no capture could otherwise catch.
    #[must_use]
    pub fn stage(self, bars: usize) -> Option<(i64, OhlcvSlice)> {
        if bars < DEMO_PREFIX_MIN_BARS {
            return None;
        }
        let slice = match self {
            Self::Complete => OhlcvSlice::Last { complete: true },
            Self::Partial => OhlcvSlice::More,
        };
        Some((DEMO_PREFIX_CANDLES, slice))
    }
}

/// `candles` one-minute venue bars for the minutes immediately before
/// `first_open`, wiggling around `anchor`, so the prefix meets the tape
/// without overlapping it.
///
/// The wiggle is a fixed function of the minute: the capture has to be the
/// same picture every run, or a visual diff means nothing.
#[must_use]
pub fn synthetic_prefix(first_open: i64, anchor: Decimal, candles: i64) -> Vec<Bar> {
    let interval = OHLCV_BASE_INTERVAL_MS;
    (-candles..0)
        .map(|minute| {
            let open_time = first_open + minute * interval;
            let open = anchor + Decimal::from(minute.rem_euclid(7) - 3);
            Bar {
                open_time,
                close_time: open_time + interval - 1,
                open,
                high: open + Decimal::from(2),
                low: open - Decimal::from(2),
                close: open + Decimal::from(minute.rem_euclid(3) - 1),
                buy_volume: Decimal::from(2),
                sell_volume: Decimal::from(3),
                trade_count: 7,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
