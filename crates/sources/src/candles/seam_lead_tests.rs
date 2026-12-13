use super::*;
use quantick_engine::time_bucket::{CALENDAR_MONTH_MS, WEEK_MS};
use rust_decimal::Decimal;

const MINUTE: i64 = OHLCV_BASE_INTERVAL_MS;
const HOUR: i64 = 60 * MINUTE;
/// Wednesday 2026-10-07T00:00:00Z.
const WED_7_OCT_2026: i64 = 1_791_331_200_000;
/// The first trade the chart retained: 06:14:03 that Wednesday.
const FIRST_TRADE: i64 = WED_7_OCT_2026 + 6 * HOUR + 14 * MINUTE + 3_000;

/// A candle `length_ms` long opening at `open_time`, its prices and
/// volumes derived from `seed` so a merge is visible.
fn candle(open_time: i64, length_ms: i64, seed: i64) -> Bar {
    Bar {
        open_time,
        close_time: open_time + length_ms - 1,
        open: Decimal::from(100 + seed),
        high: Decimal::from(110 + seed),
        low: Decimal::from(90 - seed),
        close: Decimal::from(105 + seed),
        buy_volume: Decimal::from(2),
        sell_volume: Decimal::from(3),
        trade_count: 7,
    }
}

/// Minute candles from `from` (inclusive) to `to` (exclusive).
fn minutes(from: i64, to: i64) -> Vec<Bar> {
    (0..(to - from) / MINUTE)
        .map(|index| candle(from + index * MINUTE, MINUTE, index % 9))
        .collect()
}

/// Daily candles for the `count` days before `until`, the last of them
/// being `until`'s own day when `with_today`.
fn days(until: i64, count: i64, with_today: bool) -> Vec<Bar> {
    let end = if with_today { 1 } else { 0 };
    (-count..end)
        .map(|day| candle(until + day * DAY_MS, DAY_MS, day.rem_euclid(9)))
        .collect()
}

/// A lead missing the first trade's minute before the trade.
fn partial_lead(bar: Bar) -> SeamLead {
    SeamLead::Lead { bar, whole: false }
}

fn summary(candles: &[Bar]) -> Bar {
    let mut lead = candles[0].clone();
    for candle in &candles[1..] {
        lead.absorb(candle);
    }
    lead
}

/// The 5m seam of the BTC launch: the venue's 06:10 to 06:13 minutes go
/// in front of the bar the first trade opened, and 06:14 — which the
/// trade sits inside — stays out.
#[test]
fn an_intraday_lead_holds_the_bucket_s_minutes_before_the_first_trade() {
    let held = minutes(WED_7_OCT_2026, FIRST_TRADE + HOUR);
    let lead = seam_lead(None, Some(Minutes::candles(&held)), FIRST_TRADE, 5 * MINUTE);
    let bucket = WED_7_OCT_2026 + 6 * HOUR + 10 * MINUTE;
    let expected: Vec<Bar> = held
        .iter()
        .filter(|bar| bar.open_time >= bucket && bar.close_time < FIRST_TRADE)
        .cloned()
        .collect();
    assert_eq!(expected.len(), 4, "06:10, 06:11, 06:12, 06:13");
    assert_eq!(lead, partial_lead(summary(&expected)));
    let bar = lead.into_bar().unwrap();
    assert_eq!(bar.open_time, bucket, "the bar opens on its bucket");
    assert!(bar.close_time < FIRST_TRADE, "and ends before the trade");
}

/// A one-minute bucket's only candle is the one the trade sits inside:
/// nothing goes in front, and the seconds before the trade are named.
#[test]
fn a_candle_reaching_the_first_trade_is_never_counted() {
    let held = minutes(WED_7_OCT_2026, FIRST_TRADE + HOUR);
    let unrecorded = seam_lead(None, Some(Minutes::candles(&held)), FIRST_TRADE, MINUTE);
    assert_eq!(
        unrecorded,
        SeamLead::Unrecorded {
            from_ms: FIRST_TRADE - 3_000
        }
    );
    assert!(!unrecorded.covers_seam(), "the bar misses three seconds");
    let on_the_edge = WED_7_OCT_2026 + 6 * HOUR;
    assert_eq!(
        seam_lead(None, Some(Minutes::candles(&held)), on_the_edge, HOUR),
        SeamLead::Nothing,
        "a bucket opening on the first trade has nothing before it"
    );
}

/// A base that starts inside the stretch, or ends before the trade,
/// cannot speak for it: no lead, and the stretch it misses is named.
#[test]
fn candles_that_do_not_cover_the_stretch_are_no_lead() {
    let late_start = minutes(WED_7_OCT_2026 + 6 * HOUR + 12 * MINUTE, FIRST_TRADE + HOUR);
    assert_eq!(
        seam_lead(
            None,
            Some(Minutes::candles(&late_start)),
            FIRST_TRADE,
            5 * MINUTE
        ),
        SeamLead::Uncovered {
            from_ms: WED_7_OCT_2026 + 6 * HOUR + 10 * MINUTE
        }
    );
    let early_end = minutes(WED_7_OCT_2026, WED_7_OCT_2026 + 6 * HOUR + 12 * MINUTE);
    assert!(matches!(
        seam_lead(
            None,
            Some(Minutes::candles(&early_end)),
            FIRST_TRADE,
            5 * MINUTE
        ),
        SeamLead::Uncovered { .. }
    ));
    assert!(matches!(
        seam_lead(None, Some(Minutes::candles(&[])), FIRST_TRADE, 5 * MINUTE),
        SeamLead::Uncovered { .. }
    ));
}

/// The forming day: the daily base cannot speak for the seam day, so the
/// whole lead is that day's minutes, from 00:00 to the first trade.
#[test]
fn a_daily_lead_takes_the_seam_day_from_minutes() {
    let daily = days(WED_7_OCT_2026, 30, true);
    let held = minutes(WED_7_OCT_2026 - 2 * DAY_MS, FIRST_TRADE + HOUR);
    assert_eq!(
        seam_lead(Some(&daily), None, FIRST_TRADE, DAY_MS),
        SeamLead::MinutesNotHeld {
            from_ms: WED_7_OCT_2026
        },
        "the day's own candle overlaps the trades"
    );
    let lead = seam_lead(
        Some(&daily),
        Some(Minutes::candles(&held)),
        FIRST_TRADE,
        DAY_MS,
    );
    let today: Vec<Bar> = held
        .iter()
        .filter(|bar| bar.open_time >= WED_7_OCT_2026 && bar.close_time < FIRST_TRADE)
        .cloned()
        .collect();
    assert_eq!(today.len(), 6 * 60 + 14);
    assert_eq!(lead, partial_lead(summary(&today)));
}

/// The forming week and month: whole days from the daily base, then the
/// seam day's minutes — Monday and Tuesday, then Wednesday to 06:14; the
/// first to the sixth of October, then the seventh.
#[test]
fn weekly_and_monthly_leads_join_whole_days_to_the_seam_day_s_minutes() {
    let daily = days(WED_7_OCT_2026, 60, true);
    let held = minutes(WED_7_OCT_2026 - DAY_MS, FIRST_TRADE + HOUR);
    let today: Vec<Bar> = held
        .iter()
        .filter(|bar| bar.open_time >= WED_7_OCT_2026 && bar.close_time < FIRST_TRADE)
        .cloned()
        .collect();
    for (interval, whole_days) in [(WEEK_MS, 2), (CALENDAR_MONTH_MS, 6)] {
        let from = WED_7_OCT_2026 - whole_days * DAY_MS;
        let mut parts: Vec<Bar> = daily
            .iter()
            .filter(|bar| bar.open_time >= from && bar.open_time < WED_7_OCT_2026)
            .cloned()
            .collect();
        assert_eq!(parts.len() as i64, whole_days, "{interval}");
        parts.extend(today.iter().cloned());
        let lead = seam_lead(
            Some(&daily),
            Some(Minutes::candles(&held)),
            FIRST_TRADE,
            interval,
        );
        assert_eq!(lead, partial_lead(summary(&parts)), "{interval}");
        assert_eq!(lead.into_bar().unwrap().open_time, from, "{interval}");
    }
}

/// Server-day candles: east of UTC the last whole day ends before
/// midnight and the minutes start there; west of it a day reaching past
/// the first trade overlaps it, and the lead is refused rather than
/// counting prints twice.
#[test]
fn server_day_candles_hand_over_to_minutes_where_they_end() {
    let held = minutes(WED_7_OCT_2026 - DAY_MS, FIRST_TRADE + HOUR);
    let east: Vec<Bar> = days(WED_7_OCT_2026, 10, true)
        .into_iter()
        .map(|bar| Bar {
            open_time: bar.open_time - 3 * HOUR,
            close_time: bar.close_time - 3 * HOUR,
            ..bar
        })
        .collect();
    let lead = seam_lead(
        Some(&east),
        Some(Minutes::candles(&held)),
        FIRST_TRADE,
        WEEK_MS,
    )
    .into_bar()
    .expect("a lead");
    let monday = WED_7_OCT_2026 - 2 * DAY_MS;
    assert_eq!(lead.open_time, monday, "clamped into the week");
    let minutes_in: u64 = held
        .iter()
        .filter(|bar| bar.open_time >= WED_7_OCT_2026 - 3 * HOUR && bar.close_time < FIRST_TRADE)
        .map(|bar| bar.trade_count)
        .sum();
    assert_eq!(lead.trade_count, 2 * 7 + minutes_in, "no hour twice");

    let west: Vec<Bar> = days(WED_7_OCT_2026, 10, true)
        .into_iter()
        .map(|bar| Bar {
            open_time: bar.open_time + 8 * HOUR,
            close_time: bar.close_time + 8 * HOUR,
            ..bar
        })
        .collect();
    assert_eq!(
        seam_lead(
            Some(&west),
            Some(Minutes::candles(&held)),
            FIRST_TRADE,
            WEEK_MS
        ),
        SeamLead::DaysDoNotCover { from_ms: monday }
    );
}

/// A daily base that has not reached the seam day was fetched before it:
/// its last candle is a day still forming, not a whole one.
#[test]
fn a_daily_base_that_stops_short_of_the_seam_day_is_no_lead() {
    let held = minutes(WED_7_OCT_2026 - DAY_MS, FIRST_TRADE + HOUR);
    let stale = days(WED_7_OCT_2026 - DAY_MS, 30, false);
    assert!(matches!(
        seam_lead(
            Some(&stale),
            Some(Minutes::candles(&held)),
            FIRST_TRADE,
            WEEK_MS
        ),
        SeamLead::DaysDoNotCover { .. }
    ));
}

/// A daily pane on server-day candles: the minutes start where the day
/// before the seam day ended, never at midnight. West of UTC (05:00 UTC
/// server midnight) the day before already holds 00:00 to 05:00, so the
/// minutes start at 05:00; east of it (21:00) the seam day's minutes
/// start the evening before, which no other bar holds.
#[test]
fn a_daily_lead_starts_where_the_day_before_ended() {
    let held = minutes(WED_7_OCT_2026 - DAY_MS, FIRST_TRADE + HOUR);
    let shifted = |hours: i64| -> Vec<Bar> {
        days(WED_7_OCT_2026, 10, true)
            .into_iter()
            .map(|bar| Bar {
                open_time: bar.open_time + hours * HOUR,
                close_time: bar.close_time + hours * HOUR,
                ..bar
            })
            .collect()
    };
    let traded_from = |from: i64| -> u64 {
        held.iter()
            .filter(|bar| bar.open_time >= from && bar.close_time < FIRST_TRADE)
            .map(|bar| bar.trade_count)
            .sum()
    };
    for (hours, minutes_from) in [
        (5, WED_7_OCT_2026 + 5 * HOUR),
        (-3, WED_7_OCT_2026 - 3 * HOUR),
        (0, WED_7_OCT_2026),
    ] {
        let lead = seam_lead(
            Some(&shifted(hours)),
            Some(Minutes::candles(&held)),
            FIRST_TRADE,
            DAY_MS,
        )
        .into_bar()
        .expect("a lead");
        assert_eq!(lead.trade_count, traded_from(minutes_from), "{hours}h");
        assert_eq!(lead.open_time, WED_7_OCT_2026, "{hours}h: the bucket");
    }
}

/// B3 on MetaTrader, launched before the open: the minutes end on the
/// previous session and the first trade comes at 12:00:36. Read from the
/// candles alone the stretch is uncovered; a complete answer for it says
/// nothing traded there, and the week's lead is its whole days.
#[test]
fn a_complete_answer_vouches_for_the_minutes_nothing_traded_in() {
    let first_trade = WED_7_OCT_2026 + 12 * HOUR + 36_000;
    let daily = days(WED_7_OCT_2026, 30, true);
    let previous_session = minutes(
        WED_7_OCT_2026 - DAY_MS + 13 * HOUR,
        WED_7_OCT_2026 - 3 * HOUR,
    );
    let alone = Minutes::candles(&previous_session);
    assert_eq!(
        seam_lead(Some(&daily), Some(alone), first_trade, WEEK_MS),
        SeamLead::Uncovered {
            from_ms: WED_7_OCT_2026
        }
    );
    let vouched = Minutes {
        candles: &previous_session,
        answer: MinutesAnswer::Covers {
            from_ms: WED_7_OCT_2026,
            until_ms: first_trade,
        },
    };
    let monday = WED_7_OCT_2026 - 2 * DAY_MS;
    let whole_days: Vec<Bar> = daily
        .iter()
        .filter(|bar| bar.open_time >= monday && bar.open_time < WED_7_OCT_2026)
        .cloned()
        .collect();
    let mut expected = summary(&whole_days);
    expected.close_time = WED_7_OCT_2026 - 1;
    assert_eq!(
        seam_lead(Some(&daily), Some(vouched), first_trade, WEEK_MS),
        partial_lead(expected),
        "the seconds of 12:00 before the trade are still missing"
    );
    assert_eq!(
        seam_lead(Some(&daily), Some(vouched), first_trade, DAY_MS),
        SeamLead::Unrecorded {
            from_ms: WED_7_OCT_2026 + 12 * HOUR
        }
    );
    let too_short = Minutes {
        answer: MinutesAnswer::Covers {
            from_ms: WED_7_OCT_2026 + HOUR,
            until_ms: first_trade,
        },
        ..vouched
    };
    assert!(matches!(
        seam_lead(Some(&daily), Some(too_short), first_trade, WEEK_MS),
        SeamLead::Uncovered { .. }
    ));
}

/// A lead whole to the first trade covers the seam; one from an answer
/// known to be short does not, whatever its candles reach.
#[test]
fn a_short_answer_never_makes_a_whole_lead() {
    let on_a_minute = WED_7_OCT_2026 + 6 * HOUR + 14 * MINUTE;
    let held = minutes(WED_7_OCT_2026, on_a_minute + HOUR);
    let whole = seam_lead(None, Some(Minutes::candles(&held)), on_a_minute, 5 * MINUTE);
    assert!(whole.covers_seam(), "{whole:?}");
    let short = Minutes {
        candles: &held,
        answer: MinutesAnswer::Short,
    };
    let partial = seam_lead(None, Some(short), on_a_minute, 5 * MINUTE);
    assert!(matches!(partial, SeamLead::Lead { whole: false, .. }));
    assert!(!partial.covers_seam());
}

/// The ask reads the same decision the lead does, without the fold.
#[test]
fn the_minutes_wanted_are_the_lead_s_own_decision() {
    let daily = days(WED_7_OCT_2026, 30, true);
    let held = minutes(WED_7_OCT_2026 - DAY_MS, FIRST_TRADE + HOUR);
    let late = minutes(WED_7_OCT_2026 + 6 * HOUR, FIRST_TRADE + HOUR);
    for days in [None, Some(daily.as_slice())] {
        for candles in [None, Some(held.as_slice()), Some(late.as_slice())] {
            for interval in [5 * MINUTE, DAY_MS, WEEK_MS, CALENDAR_MONTH_MS] {
                let minutes = candles.map(Minutes::candles);
                assert_eq!(
                    seam_minutes_wanted(days, minutes, FIRST_TRADE, interval),
                    seam_lead(days, minutes, FIRST_TRADE, interval).wants_minutes_from(),
                    "{interval}"
                );
            }
        }
    }
}

#[test]
fn the_lead_is_deterministic() {
    let daily = days(WED_7_OCT_2026, 60, true);
    let held = minutes(WED_7_OCT_2026 - DAY_MS, FIRST_TRADE + HOUR);
    let once = seam_lead(
        Some(&daily),
        Some(Minutes::candles(&held)),
        FIRST_TRADE,
        CALENDAR_MONTH_MS,
    );
    let twice = seam_lead(
        Some(&daily),
        Some(Minutes::candles(&held)),
        FIRST_TRADE,
        CALENDAR_MONTH_MS,
    );
    assert_eq!(once, twice);
}
