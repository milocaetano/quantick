//! The venue's record of the seam bucket before the chart's first trade.
//!
//! [`super::trim_to_seam`] drops every venue candle in the bucket the pane's
//! first engine bar opens in, because that bar covers the same window. But
//! that bar opens on the first trade the app retained, not on its bucket's
//! edge: on a daily chart opened at 06:14 the forming day holds six hours
//! less than the day did, and a week or a month misses whole days. The lead
//! is what the venue says about that missing stretch — every candle placed in
//! the seam bucket that ended before the first trade — folded into one bar
//! the chart puts in front of its first one.
//!
//! Three rules keep it honest. A candle that reaches the first trade is left
//! out, never split: its volume and extremes overlap prints the chart holds,
//! and counting them twice is worse than missing the seconds before the first
//! trade — but those seconds are then missing, and the lead says so
//! ([`SeamLead::covers_seam`]). A stretch the candles held do not reach is no
//! lead at all, never a partial one quietly presented as the venue's record:
//! the absence comes back named, so the caller can fetch what is missing. And
//! a minute with no candle is a minute nothing traded only where a complete
//! answer for that stretch says so ([`MinutesAnswer::Covers`]); an answer
//! known to be short vouches for nothing it lacks.
//!
//! A daily base cannot say anything about the seam *day*, which the chart's
//! own trades overlap; that part comes from minutes — whole days before the
//! seam day from the daily base, then minutes from where the last day before
//! the seam day ended up to the first trade. A server-day candle ends a few
//! hours either side of 00:00 UTC, so that hand-over is never assumed to be
//! midnight: west of UTC the day before already holds the seam day's first
//! hours, east of it the seam day's minutes start the evening before.
//!
//! Pure and deterministic, like the rest of [`super`].

use quantick_engine::Bar;
use quantick_engine::time_bucket::{DAY_MS, TimeBucketLaw, time_bucket_start};

use super::placement_ms;
use crate::ohlcv::OHLCV_BASE_INTERVAL_MS;

/// What the venue's candles say about the seam bucket before the first trade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeamLead {
    /// The candles placed in the seam bucket that ended before the first
    /// trade, folded into one bar stamped on the bucket's start.
    Lead {
        /// The lead.
        bar: Bar,
        /// Whether the lead and the prints together hold the whole bucket up
        /// to the first trade: false when the part of the first trade's minute
        /// before it is left out, or the minutes came from an answer known to
        /// be short.
        whole: bool,
    },
    /// Nothing to put in front, and nothing missing: the bucket opens on the
    /// first trade, or the days before it reach the trade.
    Nothing,
    /// Nothing to put in front, but the stretch from `from_ms` to the first
    /// trade lies inside the minute the trade is in, which no candle can
    /// speak for without overlapping it.
    Unrecorded {
        /// Where the stretch no candle speaks for starts.
        from_ms: i64,
    },
    /// The stretch from `from_ms` to the first trade needs minutes, and no
    /// minute candles are held.
    MinutesNotHeld {
        /// Where the minutes would have to start.
        from_ms: i64,
    },
    /// The minutes held do not cover the stretch from `from_ms` to the first
    /// trade: a lead from them would be partial, so there is none. Minutes
    /// that do can be asked for.
    Uncovered {
        /// Where the stretch the minutes do not cover starts.
        from_ms: i64,
    },
    /// The daily candles held do not cover the whole days before the seam
    /// day, or one of them reaches past the first trade: minutes cannot mend
    /// that, so there is no lead.
    DaysDoNotCover {
        /// Where the stretch the days do not cover starts.
        from_ms: i64,
    },
}

impl SeamLead {
    /// The lead bar, when there is one.
    #[must_use]
    pub fn into_bar(self) -> Option<Bar> {
        match self {
            Self::Lead { bar, .. } => Some(bar),
            _ => None,
        }
    }

    /// Whether the seam bar, with this lead in front, holds its whole bucket
    /// up to the first trade. False is a bar that knowingly omits a stretch,
    /// to be labelled partial.
    #[must_use]
    pub const fn covers_seam(&self) -> bool {
        matches!(self, Self::Nothing | Self::Lead { whole: true, .. })
    }

    /// Where the minutes this lead lacks start, when minutes could mend it.
    #[must_use]
    pub const fn wants_minutes_from(&self) -> Option<i64> {
        match self {
            Self::MinutesNotHeld { from_ms } | Self::Uncovered { from_ms } => Some(*from_ms),
            _ => None,
        }
    }

    /// A stable token for the structured log.
    #[must_use]
    pub const fn token(&self) -> &'static str {
        match self {
            Self::Lead { whole: true, .. } => "venue_lead",
            Self::Lead { whole: false, .. } => "venue_lead_partly_covered",
            Self::Nothing => "nothing_before_first_trade",
            Self::Unrecorded { .. } => "inside_the_first_trade_s_minute",
            Self::MinutesNotHeld { .. } => "minutes_not_held",
            Self::Uncovered { .. } => "candles_do_not_cover",
            Self::DaysDoNotCover { .. } => "days_do_not_cover",
        }
    }
}

/// What the answer that brought a run of minute candles can vouch for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MinutesAnswer {
    /// Nothing beyond the candles: they speak for what they reach, end to
    /// end.
    Candles,
    /// A complete answer for `from_ms..=until_ms`: a minute it lacks there is
    /// a minute nothing traded.
    Covers {
        /// The oldest millisecond the answer covers.
        from_ms: i64,
        /// The newest millisecond the answer covers, inclusive.
        until_ms: i64,
    },
    /// An answer known to be short: what it holds is real, but a hole in it
    /// may be a minute the venue did not send.
    Short,
}

/// Minute candles, ascending by `open_time`, and what their answer vouches
/// for.
#[derive(Debug, Clone, Copy)]
pub struct Minutes<'a> {
    /// The candles.
    pub candles: &'a [Bar],
    /// What the answer that brought them can vouch for.
    pub answer: MinutesAnswer,
}

impl<'a> Minutes<'a> {
    /// Candles whose answer vouches for nothing beyond themselves.
    #[must_use]
    pub const fn candles(candles: &'a [Bar]) -> Self {
        Self {
            candles,
            answer: MinutesAnswer::Candles,
        }
    }

    /// Whether these minutes speak for `from..to`: a complete answer for the
    /// stretch does, holes and all; otherwise the candles have to reach both
    /// ends.
    fn speak_for(&self, from: i64, to: i64) -> bool {
        match self.answer {
            MinutesAnswer::Covers { from_ms, until_ms } if from_ms <= from && until_ms >= to => {
                true
            }
            _ => reaches(self.candles, OHLCV_BASE_INTERVAL_MS, from, to),
        }
    }
}

/// The lead of the `interval_ms` bucket holding `first_trade_ms`, from
/// `days` (daily candles, placed by [`placement_ms`]) and `minutes`, each
/// ascending by `open_time`.
///
/// Without `days` the whole stretch comes from minutes — the case of every
/// intraday pane, and of a day pane folding minutes. With them, whole days
/// before the seam day come from the daily base and minutes cover the rest,
/// from where the last day before the seam day ended.
#[must_use]
pub fn seam_lead(
    days: Option<&[Bar]>,
    minutes: Option<Minutes<'_>>,
    first_trade_ms: i64,
    interval_ms: i64,
) -> SeamLead {
    let parts = match seam_parts(days, minutes, first_trade_ms, interval_ms) {
        Ok(parts) => parts,
        Err(absence) => return absence,
    };
    let mut lead: Option<Bar> = None;
    for candle in parts.whole_days.iter().chain(parts.minutes) {
        absorb(&mut lead, candle);
    }
    let omitted = parts.unrecorded_from < first_trade_ms;
    match lead {
        Some(mut bar) => {
            // Stamped on the bucket's start, as every candle-sourced bar is,
            // and before the first trade: a server-day candle opening the
            // evening before is the bucket's all the same.
            bar.open_time = parts.bucket;
            bar.close_time = bar
                .close_time
                .min(first_trade_ms.saturating_sub(1))
                .max(bar.open_time);
            SeamLead::Lead {
                bar,
                whole: !omitted && !parts.short,
            }
        }
        None if omitted => SeamLead::Unrecorded {
            from_ms: parts.unrecorded_from,
        },
        None => SeamLead::Nothing,
    }
}

/// Where the minutes a [`seam_lead`] lacks would have to start, when
/// minutes could mend it — the same decision, without folding anything.
#[must_use]
pub fn seam_minutes_wanted(
    days: Option<&[Bar]>,
    minutes: Option<Minutes<'_>>,
    first_trade_ms: i64,
    interval_ms: i64,
) -> Option<i64> {
    seam_parts(days, minutes, first_trade_ms, interval_ms)
        .err()?
        .wants_minutes_from()
}

/// The candles a lead folds and what it knowingly leaves out, or the named
/// absence that stands instead of a lead.
struct SeamParts<'a> {
    bucket: i64,
    whole_days: &'a [Bar],
    minutes: &'a [Bar],
    /// Where the stretch no candle can speak for starts: the first trade's
    /// own minute before it.
    unrecorded_from: i64,
    /// Whether the minutes came from an answer known to be short.
    short: bool,
}

fn seam_parts<'a>(
    days: Option<&'a [Bar]>,
    minutes: Option<Minutes<'a>>,
    first_trade_ms: i64,
    interval_ms: i64,
) -> Result<SeamParts<'a>, SeamLead> {
    let Some(law) = TimeBucketLaw::of(interval_ms) else {
        return Err(SeamLead::Nothing);
    };
    let bucket = law.start(first_trade_ms);
    let (whole_days, minutes_from) = match days {
        Some(days) => days_before_the_seam_day(days, bucket, first_trade_ms)
            .map_err(|from_ms| SeamLead::DaysDoNotCover { from_ms })?,
        None => (&[][..], bucket),
    };
    let first_minute = time_bucket_start(first_trade_ms, OHLCV_BASE_INTERVAL_MS);
    let mut parts = SeamParts {
        bucket,
        whole_days,
        minutes: &[],
        unrecorded_from: first_minute.max(minutes_from),
        short: false,
    };
    if minutes_from < first_minute {
        let Some(minutes) = minutes else {
            return Err(SeamLead::MinutesNotHeld {
                from_ms: minutes_from,
            });
        };
        if !minutes.speak_for(minutes_from, first_minute) {
            return Err(SeamLead::Uncovered {
                from_ms: minutes_from,
            });
        }
        let candles = minutes.candles;
        let start = candles.partition_point(|minute| minute.open_time < minutes_from);
        let end = candles.partition_point(|minute| minute.close_time < first_trade_ms);
        parts.minutes = &candles[start..end.max(start)];
        parts.short = minutes.answer == MinutesAnswer::Short;
    }
    Ok(parts)
}

/// The whole days of the bucket before the seam day, and where the minutes
/// take over: right after the last day held before the seam day ends, which
/// for a server-day candle is not midnight UTC. `Err` names where the days
/// fail to cover the bucket, or reach the first trade.
fn days_before_the_seam_day(
    days: &[Bar],
    bucket: i64,
    first_trade_ms: i64,
) -> Result<(&[Bar], i64), i64> {
    let seam_day = time_bucket_start(first_trade_ms, DAY_MS);
    if seam_day > bucket && !reaches(days, DAY_MS, bucket, seam_day) {
        return Err(bucket);
    }
    let whole_days = placed_in(days, bucket, seam_day);
    if whole_days
        .iter()
        .any(|day| day.close_time >= first_trade_ms)
    {
        return Err(bucket);
    }
    // The day the minutes follow: the last whole day of the bucket, or — on a
    // daily pane, whose bucket is the seam day — the day before it, which a
    // fold put in the bar before this one.
    let handed_over = whole_days
        .last()
        .or_else(|| placed_in(days, seam_day - DAY_MS, seam_day).last());
    let from = handed_over.map_or(seam_day.max(bucket), |day| day.close_time.saturating_add(1));
    Ok((whole_days, from))
}

fn absorb(lead: &mut Option<Bar>, candle: &Bar) {
    match lead {
        Some(bar) => bar.absorb(candle),
        None => *lead = Some(candle.clone()),
    }
}

/// The candles placed in `[from, to)`.
fn placed_in(candles: &[Bar], from: i64, to: i64) -> &[Bar] {
    let start = candles.partition_point(|bar| placement_ms(bar) < from);
    let end = candles.partition_point(|bar| placement_ms(bar) < to);
    &candles[start..end.max(start)]
}

/// Whether `candles`, each `unit_ms` long, reach back to `from` and forward
/// to `to`: the first is placed in a `unit_ms` window at or before `from`,
/// and the last in the window ending at `to` or later. A base fetched before
/// the stretch ended, or one that starts inside it, cannot speak for it.
fn reaches(candles: &[Bar], unit_ms: i64, from: i64, to: i64) -> bool {
    let window = |bar: &Bar| time_bucket_start(placement_ms(bar), unit_ms);
    match (candles.first(), candles.last()) {
        (Some(first), Some(last)) => {
            window(first) <= from && window(last).saturating_add(unit_ms) >= to
        }
        _ => false,
    }
}

#[cfg(test)]
#[path = "seam_lead_tests.rs"]
mod seam_lead_tests;
