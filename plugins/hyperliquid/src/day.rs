//! The day's open: read off the venue's own daily candle when a tape starts and
//! again after each 00:00 UTC. A day whose candle the venue does not serve
//! sends nothing.

use std::time::Duration;

use quantick_plugin_protocol::{Decimal, PluginCandleWire};

use crate::candles::DAY_MS;

/// How long after 00:00 UTC the next day's candle is asked for: the venue
/// opens it on its first print, not on the stroke of midnight.
pub const DAY_ROLL_GRACE_MS: i64 = 5_000;
/// How long a failed or empty read waits before it asks again.
pub const DAY_OPEN_RETRY: Duration = Duration::from_secs(60);

/// The first millisecond of the UTC day holding `now_ms`.
#[must_use]
pub fn utc_day_start(now_ms: i64) -> i64 {
    now_ms.div_euclid(DAY_MS).saturating_mul(DAY_MS)
}

/// What one read of the day's candles decides: the day and its open, if the
/// read found the day it asked for, and how long to wait before the next.
///
/// The read asked at `asked_ms` came back at `done_ms`. A read that straddled
/// 00:00 UTC found yesterday's day: it sends nothing and reads the new day at
/// once.
#[must_use]
pub fn after_read(
    candles: &[PluginCandleWire],
    asked_ms: i64,
    done_ms: i64,
) -> (Option<(i64, Decimal)>, Duration) {
    let day_start = utc_day_start(asked_ms);
    if utc_day_start(done_ms) != day_start {
        return (None, Duration::ZERO);
    }
    match candles.iter().find(|bar| bar.open_time_ms == day_start) {
        Some(bar) => {
            let until = day_start + DAY_MS + DAY_ROLL_GRACE_MS;
            let wait = until.saturating_sub(done_ms).max(0);
            let wait = Duration::from_millis(u64::try_from(wait).unwrap_or_default());
            (Some((day_start, bar.open)), wait)
        }
        None => (None, DAY_OPEN_RETRY),
    }
}

#[cfg(test)]
#[path = "day_tests.rs"]
mod day_tests;
