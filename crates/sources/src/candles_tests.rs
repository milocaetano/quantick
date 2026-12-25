use super::*;
use crate::ohlcv::OHLCV_BASE_INTERVAL_MS;
use rust_decimal::Decimal;

/// One base candle: minute `minute`, prices derived from `seed` so a merge
/// is visible in the result.
fn candle(minute: i64, seed: i64) -> Bar {
    let open_time = minute * OHLCV_BASE_INTERVAL_MS;
    Bar {
        open_time,
        close_time: open_time + OHLCV_BASE_INTERVAL_MS - 1,
        open: Decimal::from(100 + seed),
        high: Decimal::from(110 + seed),
        low: Decimal::from(90 + seed),
        close: Decimal::from(105 + seed),
        buy_volume: Decimal::from(2),
        sell_volume: Decimal::from(3),
        trade_count: 7,
    }
}

#[test]
fn only_whole_multiples_of_the_base_interval_fold() {
    assert!(
        is_foldable(OHLCV_BASE_INTERVAL_MS, 60_000),
        "the base interval folds to itself"
    );
    assert!(is_foldable(OHLCV_BASE_INTERVAL_MS, 300_000), "5m");
    assert!(is_foldable(OHLCV_BASE_INTERVAL_MS, 3_600_000), "1h");
    assert!(
        !is_foldable(OHLCV_BASE_INTERVAL_MS, 90_000),
        "90s is not a whole number of minutes"
    );
    assert!(
        !is_foldable(OHLCV_BASE_INTERVAL_MS, 1_000),
        "and nothing below the base folds"
    );
    assert!(!is_foldable(OHLCV_BASE_INTERVAL_MS, 0));
    assert!(!is_foldable(OHLCV_BASE_INTERVAL_MS, -60_000));

    assert!(
        fold(&[candle(0, 0)], OHLCV_BASE_INTERVAL_MS, 90_000).is_empty(),
        "an interval that cannot be folded to gets no bars, not approximate ones"
    );
}

#[test]
fn five_minutes_takes_first_open_last_close_and_the_extremes() {
    // Minutes 0..5 into one bucket, with the extremes in the middle.
    let base: Vec<Bar> = (0..5).map(|m| candle(m, m)).collect();

    let (folded, late) =
        fold_counting_late(&base, OHLCV_BASE_INTERVAL_MS, 5 * OHLCV_BASE_INTERVAL_MS);

    assert_eq!(late, 0, "candles in order are never late");
    assert_eq!(folded.len(), 1);
    let bar = &folded[0];
    assert_eq!(bar.open_time, 0, "the bucket opens where its first bar did");
    assert_eq!(
        bar.close_time, base[4].close_time,
        "and closes where the last did"
    );
    assert_eq!(bar.open, base[0].open);
    assert_eq!(bar.close, base[4].close);
    assert_eq!(
        bar.high,
        base.iter().map(|b| b.high).max().expect("bars"),
        "the highest high survives the fold"
    );
    assert_eq!(
        bar.low,
        base.iter().map(|b| b.low).min().expect("bars"),
        "and the lowest low"
    );
    assert_eq!(bar.buy_volume, Decimal::from(10), "volumes add up");
    assert_eq!(bar.sell_volume, Decimal::from(15));
    assert_eq!(bar.trade_count, 35);
}

/// #1355 for candles: a candle out of order never opens a bar back in time
/// or moves a bar's close back. One placed in an earlier bucket joins the
/// forming bar as the live builder takes a late print: its extremes and
/// volume count, the close and stamps stay the forming bar's latest.
#[test]
fn out_of_order_candles_never_open_a_bar_back_in_time_or_move_its_close_back() {
    let base = [
        candle(0, 0),
        candle(3, 1),
        candle(1, 2), // inside [0,5m) but closes before minute 3's candle
        candle(5, 3),
        candle(2, 4), // in [0,5m), after [5m,10m) opened
    ];

    let (folded, late) =
        fold_counting_late(&base, OHLCV_BASE_INTERVAL_MS, 5 * OHLCV_BASE_INTERVAL_MS);
    assert_eq!(late, 2, "minutes 1 and 2 arrive after a later close");

    let five_min = |bar: Bar, high: i64, low: i64| Bar {
        high: Decimal::from(high),
        low: Decimal::from(low),
        buy_volume: Decimal::from(4),
        sell_volume: Decimal::from(6),
        trade_count: 14,
        ..bar
    };
    let first = Bar {
        close: candle(3, 1).close,
        close_time: candle(3, 1).close_time,
        buy_volume: Decimal::from(6),
        sell_volume: Decimal::from(9),
        trade_count: 21,
        ..five_min(candle(0, 0), 112, 90)
    };
    assert_eq!(folded, vec![first, five_min(candle(5, 3), 114, 93)]);
}

#[test]
fn buckets_are_epoch_aligned_not_first_bar_aligned() {
    // Starting at minute 7: the 5m windows are [5,10) and [10,15), so the
    // first bucket holds three bars, not five.
    let base: Vec<Bar> = (7..13).map(|m| candle(m, 0)).collect();

    let folded = fold(&base, OHLCV_BASE_INTERVAL_MS, 5 * OHLCV_BASE_INTERVAL_MS);

    assert_eq!(folded.len(), 2);
    assert_eq!(folded[0].open_time, 7 * OHLCV_BASE_INTERVAL_MS);
    assert_eq!(
        bucket_start(folded[0].open_time, 5 * OHLCV_BASE_INTERVAL_MS),
        5 * OHLCV_BASE_INTERVAL_MS,
        "the first bucket is the venue's own [5m,10m) window"
    );
    assert_eq!(folded[1].open_time, 10 * OHLCV_BASE_INTERVAL_MS);
}

#[test]
fn an_empty_window_is_skipped_rather_than_carried_forward() {
    // Nothing traded between minute 1 and minute 20.
    let base = vec![candle(0, 0), candle(1, 1), candle(20, 2)];

    let folded = fold(&base, OHLCV_BASE_INTERVAL_MS, 5 * OHLCV_BASE_INTERVAL_MS);

    assert_eq!(
        folded.len(),
        2,
        "two buckets held bars; the three between them are gaps, not flat candles"
    );
    assert_eq!(folded[0].open_time, 0);
    assert_eq!(folded[1].open_time, 20 * OHLCV_BASE_INTERVAL_MS);
}

#[test]
fn folding_to_the_base_interval_returns_what_it_was_given() {
    let base: Vec<Bar> = (0..4).map(|m| candle(m, m)).collect();
    assert_eq!(
        fold(&base, OHLCV_BASE_INTERVAL_MS, OHLCV_BASE_INTERVAL_MS),
        base
    );
    assert!(fold(&[], OHLCV_BASE_INTERVAL_MS, 5 * OHLCV_BASE_INTERVAL_MS).is_empty());
}

#[test]
fn the_fold_is_deterministic() {
    let base: Vec<Bar> = (0..37).map(|m| candle(m, m % 7)).collect();
    let once = fold(&base, OHLCV_BASE_INTERVAL_MS, 15 * OHLCV_BASE_INTERVAL_MS);
    let twice = fold(&base, OHLCV_BASE_INTERVAL_MS, 15 * OHLCV_BASE_INTERVAL_MS);
    assert_eq!(once, twice, "same bars in, same bars out");
}

use quantick_engine::time_bucket::CALENDAR_MONTH_MS;

/// 2024-01-29T00:00:00Z, a Monday.
const MON_29_JAN_2024: i64 = 1_706_486_400_000;

/// One daily candle `day` days after Monday 2024-01-29, opening `shift_ms`
/// away from 00:00 UTC.
fn daily(day: i64, shift_ms: i64) -> Bar {
    let open_time = MON_29_JAN_2024 + day * DAY_MS + shift_ms;
    Bar {
        open_time,
        close_time: open_time + DAY_MS - 1,
        ..candle(0, day)
    }
}

#[test]
fn a_daily_base_folds_to_days_weeks_and_months_but_nothing_shorter() {
    assert!(is_foldable(DAY_MS, DAY_MS));
    assert!(is_foldable(DAY_MS, 2 * DAY_MS));
    assert!(is_foldable(DAY_MS, WEEK_MS));
    assert!(is_foldable(DAY_MS, CALENDAR_MONTH_MS));
    assert!(!is_foldable(DAY_MS, 3_600_000), "a day holds no hour");
    assert!(is_foldable(OHLCV_BASE_INTERVAL_MS, CALENDAR_MONTH_MS));
    assert!(is_foldable(OHLCV_BASE_INTERVAL_MS, WEEK_MS));
    assert!(
        !is_foldable(5 * 3_600_000, WEEK_MS),
        "five-hour candles do not tile the Monday a week opens on"
    );
    assert!(!is_foldable(0, DAY_MS));
}

#[test]
fn daily_candles_fold_to_monday_weeks_and_calendar_months() {
    // Monday 29 January to Sunday 3 March 2024: five whole weeks.
    let base: Vec<Bar> = (0..35).map(|day| daily(day, 0)).collect();

    let weeks = fold(&base, DAY_MS, WEEK_MS);
    assert_eq!(weeks.len(), 5);
    for (index, week) in weeks.iter().enumerate() {
        let monday = MON_29_JAN_2024 + i64::try_from(index).unwrap() * WEEK_MS;
        assert_eq!(week.open_time, monday, "week {index} opens on its Monday");
        assert_eq!(week.close_time, monday + WEEK_MS - 1);
    }

    let months = fold(&base, DAY_MS, CALENDAR_MONTH_MS);
    let days_in: Vec<i64> = months
        .iter()
        .map(|month| (month.close_time + 1 - month.open_time) / DAY_MS)
        .collect();
    assert_eq!(
        days_in,
        [31, 29, 31],
        "each month stamped whole, a leap February among them"
    );
    assert!(
        starts_inside_bucket(&base, DAY_MS, CALENDAR_MONTH_MS),
        "and the record held only January's last three days"
    );
    assert_eq!(
        months[1].open_time,
        MON_29_JAN_2024 + 3 * DAY_MS,
        "1 February"
    );
}

/// A MetaTrader D1 candle is cut at the server's midnight. On a server two
/// hours ahead of UTC, Monday's candle opens at 22:00 on Sunday — and
/// still belongs to Monday's week, where most of it lies.
#[test]
fn a_server_day_candle_lands_in_the_utc_day_holding_most_of_it() {
    let two_hours = 2 * 3_600_000;
    let base: Vec<Bar> = (6..9).map(|day| daily(day, -two_hours)).collect();

    let weeks = fold(&base, DAY_MS, WEEK_MS);
    assert_eq!(weeks.len(), 2, "Sunday's candle, then Monday and Tuesday's");
    assert_eq!(
        bucket_start(placement_ms(&weeks[1]), WEEK_MS),
        MON_29_JAN_2024 + WEEK_MS
    );

    // The pane's own bars begin on Tuesday: Monday's server-day candle
    // stays, Tuesday's goes, though both open the evening before.
    let first_engine = Bar {
        open_time: MON_29_JAN_2024 + 8 * DAY_MS + 3_600_000,
        close_time: MON_29_JAN_2024 + 8 * DAY_MS + 3_600_000,
        ..candle(0, 0)
    };
    let days = trim_to_seam(
        fold(&base, DAY_MS, DAY_MS),
        Some(&first_engine),
        None,
        DAY_MS,
    );
    assert_eq!(days.len(), 2);
    assert_eq!(
        days[1].open_time,
        MON_29_JAN_2024 + 7 * DAY_MS,
        "stamped inside the UTC day it was placed in"
    );
}

/// A server-day candle folds to a bar stamped inside the UTC bucket it was
/// placed in, east of UTC and west of it, so a slot lookup or the
/// crosshair finds it on the same day an intraday pane draws.
#[test]
fn a_folded_server_day_candle_is_stamped_inside_its_utc_bucket() {
    let hours = 3_600_000;
    for offset in [-3 * hours, 5 * hours] {
        let base: Vec<Bar> = (6..9).map(|day| daily(day, offset)).collect();
        for interval in [DAY_MS, WEEK_MS, CALENDAR_MONTH_MS] {
            for bar in fold(&base, DAY_MS, interval) {
                let bucket = bucket_start(placement_ms(&bar), interval);
                let end = quantick_engine::time_bucket::time_bucket_end(bucket, interval);
                assert!(
                    bucket <= bar.open_time && bar.open_time <= bar.close_time,
                    "{offset} {interval}: {bar:?}"
                );
                assert!(bar.close_time < end, "{offset} {interval}: {bar:?}");
                assert_eq!(bucket_start(bar.open_time, interval), bucket);
            }
        }
        let days = fold(&base, DAY_MS, DAY_MS);
        assert_eq!(days.len(), 3, "one bar per server day");
        for (day, bar) in (6..9).zip(&days) {
            let midnight = MON_29_JAN_2024 + day * DAY_MS;
            assert_eq!(
                (bar.open_time, bar.close_time),
                (midnight, midnight + DAY_MS - 1),
                "{offset}: the UTC day, not the server's"
            );
        }
        assert_eq!(
            days.iter()
                .map(|bar| bucket_start(bar.open_time, DAY_MS))
                .collect::<Vec<_>>(),
            (6..9)
                .map(|day| MON_29_JAN_2024 + day * DAY_MS)
                .collect::<Vec<_>>(),
            "{offset}"
        );
    }
}

/// MetaTrader on a server three hours behind UTC: its days open at 03:00
/// UTC, and the month's first trading day is the 5th. The folded day,
/// week and month open on their UTC bucket and close on its last
/// millisecond, whatever the server's offset.
#[test]
fn bars_folded_from_server_days_are_stamped_on_their_utc_bucket() {
    let three = 3 * 3_600_000;
    let base: Vec<Bar> = (7..19).map(|day| daily(day, three)).collect();
    let week = &fold(&base, DAY_MS, WEEK_MS)[0];
    let monday = MON_29_JAN_2024 + WEEK_MS;
    assert_eq!(
        (week.open_time, week.close_time),
        (monday, monday + WEEK_MS - 1)
    );
    let month = &fold(&base, DAY_MS, CALENDAR_MONTH_MS)[0];
    let first_of_february = MON_29_JAN_2024 + 3 * DAY_MS;
    assert_eq!(month.open_time, first_of_february, "not the 5th at 03:00");
    assert_eq!(
        month.close_time,
        first_of_february + 29 * DAY_MS - 1,
        "29 February's last millisecond"
    );
    let minutes: Vec<Bar> = (3..9).map(|minute| candle(minute, 0)).collect();
    assert_eq!(
        fold(&minutes, OHLCV_BASE_INTERVAL_MS, 5 * 60_000)[0].open_time,
        3 * 60_000,
        "minutes keep the first traded minute"
    );
}

/// The record's start cuts into its first bucket: a five-year daily
/// answer opening on a Friday, a minute base opening at 07:45.
#[test]
fn a_record_that_starts_inside_its_first_bucket_is_named() {
    let from_friday: Vec<Bar> = (4..20).map(|day| daily(day, 0)).collect();
    assert!(starts_inside_bucket(&from_friday, DAY_MS, WEEK_MS));
    assert!(!starts_inside_bucket(&from_friday, DAY_MS, DAY_MS));
    let from_monday: Vec<Bar> = (0..20).map(|day| daily(day, 0)).collect();
    assert!(!starts_inside_bucket(&from_monday, DAY_MS, WEEK_MS));
    assert!(starts_inside_bucket(
        &from_monday,
        DAY_MS,
        CALENDAR_MONTH_MS
    ));
    let from_07_45: Vec<Bar> = (465..500).map(|minute| candle(minute, 0)).collect();
    assert!(starts_inside_bucket(
        &from_07_45,
        OHLCV_BASE_INTERVAL_MS,
        DAY_MS
    ));
    assert!(!starts_inside_bucket(
        &from_07_45,
        OHLCV_BASE_INTERVAL_MS,
        5 * 60_000
    ));
    assert!(!starts_inside_bucket(&[], DAY_MS, WEEK_MS));
}

/// Both trims place a candle by the same rule, so the unfolded base and
/// the folded one stop at the same seam.
#[test]
fn both_trims_cut_a_server_day_candle_at_the_same_seam() {
    let base: Vec<Bar> = (6..9).map(|day| daily(day, -2 * 3_600_000)).collect();
    let first_engine = Bar {
        open_time: MON_29_JAN_2024 + 8 * DAY_MS + 3_600_000,
        close_time: MON_29_JAN_2024 + 8 * DAY_MS + 3_600_000,
        ..candle(0, 0)
    };
    let borrowed = trim_borrowed_to_seam(&base, Some(&first_engine), None, DAY_MS);
    let owned = trim_to_seam(
        fold(&base, DAY_MS, DAY_MS),
        Some(&first_engine),
        None,
        DAY_MS,
    );
    assert_eq!(
        borrowed.len(),
        2,
        "Tuesday's candle opens on Monday evening"
    );
    assert_eq!(fold(&borrowed, DAY_MS, DAY_MS), owned);
}

/// The seam rule: history folded from venue candles and bars the engine
/// cuts from trades at the same instants fall into the same buckets, with
/// the same prices, for a day, a week and a calendar month.
#[test]
fn the_fold_and_the_live_builder_agree_on_every_calendar_bucket() {
    use quantick_engine::{BarBuilder, Side, TimeBarBuilder, Trade};
    // Every six hours from 25 January to 5 March 2024.
    let start = MON_29_JAN_2024 - 4 * DAY_MS;
    let minutes: Vec<i64> = (0..160).map(|step| start + step * 6 * 3_600_000).collect();
    for interval in [DAY_MS, WEEK_MS, CALENDAR_MONTH_MS] {
        let base: Vec<Bar> = minutes
            .iter()
            .enumerate()
            .map(|(seed, &open_time)| Bar {
                open_time,
                close_time: open_time + OHLCV_BASE_INTERVAL_MS - 1,
                ..candle(0, i64::try_from(seed).unwrap())
            })
            .collect();
        let folded = fold(&base, OHLCV_BASE_INTERVAL_MS, interval);

        let mut builder = TimeBarBuilder::new(interval);
        let mut built = Vec::new();
        for bar in &base {
            for price in [bar.open, bar.close] {
                let trade = Trade {
                    agg_id: 0,
                    timestamp_ms: bar.open_time + 1_000,
                    price,
                    quantity: Decimal::ONE,
                    side: Side::Buy,
                };
                built.extend(builder.push(&trade));
            }
        }
        built.extend(builder.partial().cloned());

        let buckets = |bars: &[Bar]| -> Vec<i64> {
            bars.iter()
                .map(|bar| bucket_start(bar.open_time, interval))
                .collect()
        };
        assert_eq!(buckets(&folded), buckets(&built), "{interval}");
        for (venue, live) in folded.iter().zip(&built) {
            assert_eq!(
                (venue.open, venue.close),
                (live.open, live.close),
                "{interval}"
            );
        }
    }
}

/// An older slice is spliced in front so the prefix stays strictly
/// ascending; one overlapping what is held keeps the candle on screen.
#[test]
fn older_candles_go_in_front_and_an_overlap_keeps_the_held_candle() {
    let mut base = vec![candle(3, 0), candle(4, 0)];
    merge_older_candles(&mut base, vec![candle(1, 0), candle(2, 0)]);
    let opens = |bars: &[Bar]| bars.iter().map(|bar| bar.open_time).collect::<Vec<_>>();
    let minute = OHLCV_BASE_INTERVAL_MS;
    assert_eq!(opens(&base), [minute, 2 * minute, 3 * minute, 4 * minute]);
    merge_older_candles(&mut base, vec![candle(0, 9), candle(1, 9)]);
    assert_eq!(
        opens(&base),
        [0, minute, 2 * minute, 3 * minute, 4 * minute]
    );
    assert_eq!(base[0].open, Decimal::from(109), "the new minute is taken");
    assert_eq!(base[1].open, Decimal::from(100), "the held minute wins");
}

/// Published words: a client matches on them, so none may change.
#[test]
fn each_older_candles_state_keeps_its_published_word() {
    use OlderCandles::*;
    let words = [
        (Available, "available"),
        (FeedServesNone, "feed_serves_none"),
        (NoChartCutByTime, "no_chart_cut_by_time"),
        (Fetching, "fetching"),
        (NotArrivedYet, "not_arrived_yet"),
        (RecordStartsHere, "record_starts_here"),
    ];
    for (state, word) in words {
        assert_eq!(state.word(), word, "{state:?}");
    }
}
