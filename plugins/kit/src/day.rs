//! The day's open: read off the venue's own daily candle when a tape starts and
//! again after each 00:00 UTC. A day whose candle the venue does not serve
//! sends nothing.

use std::future::Future;
use std::time::Duration;

use quantick_plugin_protocol::Decimal;

use crate::session::wall_clock_ms;

/// One UTC day.
pub const DAY_MS: i64 = 24 * 60 * 60 * 1_000;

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

/// What one read of the day's candles, as `(open time, open)`, decides: the day
/// and its open, if the read found the day it asked for, and how long to wait
/// before the next.
///
/// The read asked at `asked_ms` came back at `done_ms`. A read that straddled
/// 00:00 UTC found yesterday's day: it sends nothing and reads the new day at
/// once.
#[must_use]
pub fn after_read(
    candles: impl IntoIterator<Item = (i64, Decimal)>,
    asked_ms: i64,
    done_ms: i64,
) -> (Option<(i64, Decimal)>, Duration) {
    let day_start = utc_day_start(asked_ms);
    if utc_day_start(done_ms) != day_start {
        return (None, Duration::ZERO);
    }
    match candles.into_iter().find(|(time, _)| *time == day_start) {
        Some(found) => {
            let until = day_start + DAY_MS + DAY_ROLL_GRACE_MS;
            let wait = until.saturating_sub(done_ms).max(0);
            let wait = Duration::from_millis(u64::try_from(wait).unwrap_or_default());
            (Some(found), wait)
        }
        None => (None, DAY_OPEN_RETRY),
    }
}

/// Keeps the day's open current until `report` answers `false` or the task is
/// dropped. `read` gives the venue's daily candles of `[from_ms, to_ms]`.
pub async fn keep_open<R, F, S, A>(read: R, report: S)
where
    R: Fn(i64, i64) -> F,
    F: Future<Output = Vec<(i64, Decimal)>>,
    S: Fn(i64, Decimal) -> A,
    A: Future<Output = bool>,
{
    loop {
        let asked = wall_clock_ms();
        let candles = read(utc_day_start(asked), asked).await;
        let (open, wait) = after_read(candles, asked, wall_clock_ms());
        if let Some((day_start, open)) = open
            && !report(day_start, open).await
        {
            return;
        }
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
#[path = "day_tests.rs"]
mod day_tests;
