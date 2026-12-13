use super::*;
use quantick_engine::time_bucket::{CALENDAR_MONTH_MS, DAY_MS, WEEK_MS};

#[test]
fn days_are_wanted_only_when_every_pane_is_cut_at_a_day_or_longer() {
    let minute = OHLCV_BASE_INTERVAL_MS;
    let day = OHLCV_DAILY_INTERVAL_MS;
    let wanted = |panes: &[Option<i64>], lead_in: bool| {
        CandleBaseInterval::wanted_for(panes.iter().copied(), lead_in)
    };
    assert_eq!(wanted(&[Some(DAY_MS)], false), day);
    assert_eq!(
        wanted(&[Some(WEEK_MS), Some(CALENDAR_MONTH_MS)], false),
        day
    );
    assert_eq!(wanted(&[Some(DAY_MS), Some(5 * minute)], false), minute);
    assert_eq!(
        wanted(&[Some(36 * 3_600_000)], false),
        minute,
        "36h is no whole day"
    );
    assert_eq!(
        wanted(&[None, Some(DAY_MS)], false),
        day,
        "a tick pane wants nothing"
    );
    assert_eq!(
        wanted(&[None, Some(DAY_MS)], true),
        minute,
        "unless it leads in"
    );
    assert_eq!(
        wanted(&[Some(500), Some(DAY_MS)], false),
        day,
        "nor a sub-minute pane"
    );
    assert_eq!(wanted(&[], false), minute);
}

#[test]
fn the_first_candles_set_the_base_and_later_ones_must_match() {
    let mut base = CandleBaseInterval::default();
    assert_eq!(
        base.want(OHLCV_DAILY_INTERVAL_MS),
        Some(OHLCV_BASE_INTERVAL_MS)
    );
    assert_eq!(
        base.want(OHLCV_DAILY_INTERVAL_MS),
        None,
        "no change, no news"
    );
    // A provider without days answers in minutes: held, and days still wanted.
    assert_eq!(base.admit(OHLCV_BASE_INTERVAL_MS, true, true), Ok(()));
    assert_eq!(base.held_ms(), OHLCV_BASE_INTERVAL_MS);
    assert_eq!(base.wanted_ms(), OHLCV_DAILY_INTERVAL_MS);
    assert_eq!(
        base.admit(OHLCV_DAILY_INTERVAL_MS, false, true),
        Err(OHLCV_BASE_INTERVAL_MS),
        "a day slice cannot join a base of minutes"
    );
    assert_eq!(base.admit(OHLCV_DAILY_INTERVAL_MS, false, false), Ok(()));
    assert_eq!(base.admit(0, true, true), Err(0));
}

fn candle(open_time: i64) -> Bar {
    Bar {
        open_time,
        close_time: open_time + OHLCV_BASE_INTERVAL_MS - 1,
        open: rust_decimal::Decimal::ONE,
        high: rust_decimal::Decimal::ONE,
        low: rust_decimal::Decimal::ONE,
        close: rust_decimal::Decimal::ONE,
        buy_volume: rust_decimal::Decimal::ONE,
        sell_volume: rust_decimal::Decimal::ZERO,
        trade_count: 1,
    }
}

/// 5m to 1d and back: the minute base, with what *load older* learned
/// about it, comes back as it was parked, and the days wait their turn.
#[test]
fn a_settled_base_is_parked_and_comes_back_for_its_own_wish() {
    let mut base = CandleBaseInterval::default();
    let minutes = vec![candle(0), candle(60_000)];
    let was = base.want(OHLCV_DAILY_INTERVAL_MS).unwrap();
    assert_eq!(
        base.swap_parked(was, Some(minutes.clone()), true),
        None,
        "nothing parked for days yet"
    );
    assert_eq!(base.admit(OHLCV_DAILY_INTERVAL_MS, true, true), Ok(()));
    let was = base.want(OHLCV_BASE_INTERVAL_MS).unwrap();
    let days = vec![candle(0)];
    assert_eq!(
        base.swap_parked(was, Some(days.clone()), false),
        Some(RestoredBase {
            bars: minutes,
            older_exhausted: true
        })
    );
    assert_eq!(base.held_ms(), OHLCV_BASE_INTERVAL_MS, "held as served");
    let was = base.want(OHLCV_DAILY_INTERVAL_MS).unwrap();
    assert_eq!(
        base.swap_parked(was, None, false),
        Some(RestoredBase {
            bars: days,
            older_exhausted: false
        })
    );
    assert_eq!(base.held_ms(), OHLCV_DAILY_INTERVAL_MS);
}

/// Each base reads its own generation: days arriving leave the minutes'
/// answer standing, and a parked base whose answer moved is dropped.
#[test]
fn each_base_reads_its_own_generation() {
    let mut caps = FeedCapabilities::none();
    let mut base = CandleBaseInterval::default();
    assert!(!base.observe(&caps));
    caps.ohlcv_daily_generation = 1;
    assert!(!base.observe(&caps), "a daily block: minutes unchanged");
    caps.ohlcv_generation = 1;
    assert!(base.observe(&caps));

    let was = base.want(OHLCV_DAILY_INTERVAL_MS).unwrap();
    base.swap_parked(was, Some(vec![candle(0)]), false);
    caps.ohlcv_daily_generation = 2;
    assert!(base.observe(&caps), "the days answer moved");
    let was = base.want(OHLCV_BASE_INTERVAL_MS).unwrap();
    assert!(
        base.swap_parked(was, None, false).is_some(),
        "the parked minutes' answer did not move"
    );
    let was = base.want(OHLCV_DAILY_INTERVAL_MS).unwrap();
    base.swap_parked(was, Some(vec![candle(0)]), false);
    caps.ohlcv_generation = 2;
    assert!(!base.observe(&caps));
    let was = base.want(OHLCV_BASE_INTERVAL_MS).unwrap();
    assert_eq!(
        base.swap_parked(was, None, false),
        None,
        "the parked minutes went stale"
    );
    base.forget_generations();
    assert!(base.observe(&caps));
}

/// A daily base's seam lead lacks the seam day's minutes: they are asked
/// for once, unsliced, parked beside the days, and read back for the
/// lead — and a trip to an intraday pane gets them back as its base.
#[test]
fn the_seam_lead_s_minutes_are_asked_once_and_parked_beside_the_days() {
    let day = OHLCV_DAILY_INTERVAL_MS;
    let minute = OHLCV_BASE_INTERVAL_MS;
    let mut base = CandleBaseInterval::default();
    base.want(day);
    base.swap_parked(minute, None, false);
    assert_eq!(base.admit(day, true, true), Ok(()));
    // Ten whole days, the seam day's among them, and a first trade six
    // hours into it.
    let days: Vec<Bar> = (0..10)
        .map(|index| Bar {
            close_time: index * DAY_MS + DAY_MS - 1,
            ..candle(index * DAY_MS)
        })
        .collect();
    let first_trade = 9 * DAY_MS + 6 * 3_600_000 + 5_000;
    let seams = [(first_trade, DAY_MS), (first_trade, WEEK_MS)];
    assert!(matches!(
        base.seam_lead(&days, first_trade, DAY_MS),
        SeamLead::MinutesNotHeld { .. }
    ));
    let ask = base.seam_minutes_ask(&days, seams).expect("asked");
    assert_eq!(
        ask,
        CandleAsk {
            interval_ms: minute,
            span_ms: first_trade - 9 * DAY_MS,
            slice_ms: None,
            before_ms: Some(first_trade),
        },
        "the seam day up to the first trade, not a week"
    );
    base.seam_minutes_sent(&ask);
    assert!(base.seam_minutes_out());
    assert_eq!(base.seam_minutes_ask(&days, seams), None, "one at a time");

    // Refused: nobody looked, so it may go out again.
    base.take_seam_minutes(minute, Vec::new(), OhlcvSlice::Refused);
    assert_eq!(base.seam_minutes_ask(&days, seams), Some(ask));
    base.seam_minutes_sent(&ask);
    let minutes: Vec<Bar> = (0..(2 * 1_440))
        .map(|index| candle(8 * DAY_MS + index * minute))
        .collect();
    base.take_seam_minutes(minute, minutes.clone(), OhlcvSlice::Last { complete: true });
    assert!(!base.seam_minutes_out());
    assert_eq!(base.parked_minutes(), Some(minutes.as_slice()));
    assert_eq!(base.held_ms(), day, "the days are still the base");
    let lead = base
        .seam_lead(&days, first_trade, DAY_MS)
        .into_bar()
        .expect("a lead");
    assert_eq!(lead.open_time, 9 * DAY_MS);
    assert_eq!(lead.trade_count, 6 * 60, "00:00 to 06:00, no more");
    assert_eq!(
        base.seam_minutes_ask(&days, seams),
        None,
        "parked: not again"
    );

    let was = base.want(minute).unwrap();
    assert_eq!(
        base.swap_parked(was, Some(days), false),
        None,
        "a seam's day of minutes is no intraday base"
    );
}

/// A stale reply is forgotten, so the request may go out again; an empty
/// answer is an answer, and is not asked again.
#[test]
fn a_dropped_or_empty_seam_minutes_reply_settles_the_ask() {
    let day = OHLCV_DAILY_INTERVAL_MS;
    let mut base = CandleBaseInterval::default();
    base.want(day);
    assert_eq!(base.admit(day, true, true), Ok(()));
    let days: Vec<Bar> = (0..3)
        .map(|index| Bar {
            close_time: index * DAY_MS + DAY_MS - 1,
            ..candle(index * DAY_MS)
        })
        .collect();
    let first_trade = 2 * DAY_MS + 60_000_000;
    let seams = [(first_trade, DAY_MS)];
    let ask = base.seam_minutes_ask(&days, seams).expect("asked");
    base.seam_minutes_sent(&ask);
    base.forget_seam_minutes();
    assert_eq!(base.seam_minutes_ask(&days, seams), Some(ask));
    base.seam_minutes_sent(&ask);
    assert_eq!(
        base.take_seam_minutes(
            OHLCV_BASE_INTERVAL_MS,
            Vec::new(),
            OhlcvSlice::Last { complete: true },
        ),
        SeamMinutesTaken::Kept
    );
    assert_eq!(base.parked_minutes(), Some(&[][..]), "nothing traded");
    assert_eq!(base.seam_minutes_ask(&days, seams), None);
    assert_eq!(
        base.seam_lead(&days, first_trade, DAY_MS),
        SeamLead::Nothing,
        "the trade opens its minute, and nothing before it is missing"
    );
    // An intraday pane on a minute base reaching the first trade: no ask.
    let minutes: Vec<Bar> = (0..3 * 1_440)
        .map(|index| candle(index * OHLCV_BASE_INTERVAL_MS))
        .collect();
    let held = CandleBaseInterval::default();
    assert_eq!(held.seam_minutes_ask(&minutes, seams), None);
}

/// Ten whole days, the tenth the seam day, held as the daily base.
fn on_days() -> (CandleBaseInterval, Vec<Bar>) {
    let mut base = CandleBaseInterval::default();
    base.want(OHLCV_DAILY_INTERVAL_MS);
    assert_eq!(base.admit(OHLCV_DAILY_INTERVAL_MS, true, true), Ok(()));
    let days = (0..10)
        .map(|index| Bar {
            close_time: index * DAY_MS + DAY_MS - 1,
            ..candle(index * DAY_MS)
        })
        .collect();
    (base, days)
}

/// A reconnect dropped the channel a seam-minutes request was out on,
/// and the request stayed out — so the next days reply was taken for the
/// minutes and the lead was lost for the session.
#[test]
fn a_dropped_channel_lets_the_seam_minutes_go_out_again() {
    let (mut base, days) = on_days();
    let seams = [(9 * DAY_MS + 3_600_000, WEEK_MS)];
    let ask = base.seam_minutes_ask(&days, seams).expect("asked");
    base.seam_minutes_sent(&ask);
    base.channel_dropped();
    assert!(!base.seam_minutes_out(), "nothing will answer it");
    assert_eq!(base.seam_minutes_ask(&days, seams), Some(ask));
}

/// The parked minutes' answer moved while a seam-minutes request was
/// out, and the request was forgotten — so its reply was taken for the
/// base. It stays out, stale, and is discarded.
#[test]
fn a_seam_reply_about_minutes_that_went_stale_is_discarded() {
    let (mut base, days) = on_days();
    let minute = OHLCV_BASE_INTERVAL_MS;
    // Minutes parked by a trip from 5m, ending the day before the seam.
    let parked: Vec<Bar> = (0..1_440)
        .map(|index| candle(8 * DAY_MS + index * minute))
        .collect();
    base.parked = Some(ParkedBase {
        wanted_ms: minute,
        held_ms: minute,
        bars: parked,
        older_exhausted: false,
    });
    let first_trade = 9 * DAY_MS + 3_600_000;
    let seams = [(first_trade, DAY_MS)];
    let ask = base
        .seam_minutes_ask(&days, seams)
        .expect("uncovered: asked");
    base.seam_minutes_sent(&ask);
    let mut caps = FeedCapabilities::none();
    caps.ohlcv_generation = 7;
    assert!(!base.observe(&caps), "the days' answer did not move");
    assert!(base.seam_minutes_out(), "its reply is still not the base's");
    let reply: Vec<Bar> = (0..60)
        .map(|index| candle(9 * DAY_MS + index * minute))
        .collect();
    assert_eq!(
        base.take_seam_minutes(minute, reply, OhlcvSlice::Last { complete: true }),
        SeamMinutesTaken::Discarded
    );
    assert_eq!(base.parked_minutes(), None);
    assert_eq!(
        base.held_ms(),
        OHLCV_DAILY_INTERVAL_MS,
        "the days stay the base"
    );
    assert_eq!(
        base.seam_minutes_ask(&days, seams).map(|ask| ask.before_ms),
        Some(Some(first_trade)),
        "and the minutes are asked again"
    );
}

/// An uncovered lead was a dead end. A minute base fetched before the
/// session opened asks for the stretch up to the first trade; a complete
/// answer with nothing in it vouches that nothing traded, and the
/// stretch is not asked again.
#[test]
fn an_uncovered_lead_asks_for_its_stretch_once() {
    let minute = OHLCV_BASE_INTERVAL_MS;
    let mut base = CandleBaseInterval::default();
    let held: Vec<Bar> = (0..600).map(|index| candle(index * minute)).collect();
    let first_trade = 12 * 3_600_000 + 2 * minute + 36_000;
    let seams = [(first_trade, 5 * minute)];
    assert!(matches!(
        base.seam_lead(&held, first_trade, 5 * minute),
        SeamLead::Uncovered { .. }
    ));
    let ask = base.seam_minutes_ask(&held, seams).expect("asked");
    assert_eq!(ask.before_ms, Some(first_trade));
    assert_eq!(ask.span_ms, first_trade - 12 * 3_600_000);
    base.seam_minutes_sent(&ask);
    assert_eq!(
        base.take_seam_minutes(minute, Vec::new(), OhlcvSlice::Last { complete: true }),
        SeamMinutesTaken::JoinBase(Vec::new())
    );
    assert_eq!(
        base.seam_lead(&held, first_trade, 5 * minute),
        SeamLead::Unrecorded {
            from_ms: 12 * 3_600_000 + 2 * minute
        }
    );
    assert_eq!(base.seam_minutes_ask(&held, seams), None);
}

/// A short answer was taken as a whole one. It vouches for nothing, the
/// stretch is asked once more, and after that the absence stays named
/// rather than asked for forever.
#[test]
fn a_short_seam_answer_is_retried_once_and_never_whole() {
    let (mut base, days) = on_days();
    let minute = OHLCV_BASE_INTERVAL_MS;
    let first_trade = 9 * DAY_MS + 3_600_000;
    let seams = [(first_trade, WEEK_MS)];
    // The newer half of the stretch: the venue stopped answering.
    let newer: Vec<Bar> = (30..60)
        .map(|index| candle(9 * DAY_MS + index * minute))
        .collect();
    for _ in 0..SEAM_MINUTES_ASKS {
        let ask = base.seam_minutes_ask(&days, seams).expect("asked");
        base.seam_minutes_sent(&ask);
        base.take_seam_minutes(minute, newer.clone(), OhlcvSlice::Last { complete: false });
        assert!(matches!(
            base.seam_lead(&days, first_trade, WEEK_MS),
            SeamLead::Uncovered { .. }
        ));
    }
    assert_eq!(base.seam_minutes_ask(&days, seams), None, "bounded");
    // A short answer whose candles do reach is a lead, labelled partial.
    let whole_hour: Vec<Bar> = (0..60)
        .map(|index| candle(9 * DAY_MS + index * minute))
        .collect();
    base.parked.as_mut().unwrap().bars = whole_hour;
    assert!(matches!(
        base.seam_lead(&days, first_trade, WEEK_MS),
        SeamLead::Lead { whole: false, .. }
    ));
}

#[test]
fn a_daily_request_reaches_years_in_one_reply() {
    let mut base = CandleBaseInterval::default();
    assert_eq!(
        base.ask(true),
        CandleAsk {
            interval_ms: OHLCV_BASE_INTERVAL_MS,
            span_ms: crate::ohlcv::TIME_HISTORY_SPAN_MS,
            slice_ms: Some(OHLCV_SLICE_SPAN_MS),
            before_ms: None,
        }
    );
    assert_eq!(
        base.ask(false).slice_ms,
        None,
        "the progressive switch off asks for the whole span in one reply"
    );
    base.want(OHLCV_DAILY_INTERVAL_MS);
    assert_eq!(
        base.ask(true),
        CandleAsk {
            interval_ms: OHLCV_DAILY_INTERVAL_MS,
            span_ms: crate::ohlcv::DAILY_HISTORY_SPAN_MS,
            slice_ms: None,
            before_ms: None,
        }
    );
}
