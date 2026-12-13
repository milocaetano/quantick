use super::*;
use quantick_engine::time_bucket::DAY_MS;
use rust_decimal::Decimal;

const MINUTE: i64 = OHLCV_BASE_INTERVAL_MS;
const DAY: i64 = 20_000 * DAY_MS;

fn minute(open_time: i64) -> Bar {
    Bar {
        open_time,
        close_time: open_time + MINUTE - 1,
        open: Decimal::ONE,
        high: Decimal::TWO,
        low: Decimal::ONE,
        close: Decimal::ONE,
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ZERO,
        trade_count: 1,
    }
}

fn minutes(from: i64, count: i64) -> Vec<Bar> {
    (0..count)
        .map(|index| minute(from + index * MINUTE))
        .collect()
}

#[test]
fn the_stretch_runs_from_the_earliest_lack_to_the_latest_first_trade() {
    let first_trade = DAY + 10 * 60 * MINUTE + 7 * MINUTE;
    assert_eq!(
        seam_stretch([(DAY + 10 * 60 * MINUTE, first_trade), (DAY, first_trade)]),
        Some((DAY, first_trade))
    );
    assert_eq!(seam_stretch([(DAY, DAY)]), None, "nothing before it");
}

#[test]
fn the_stretch_is_asked_once_and_a_whole_answer_settles_it() {
    let first_trade = DAY + 7 * MINUTE;
    let stretch = Some((DAY, first_trade));
    let mut seam = SeamMinutes::default();
    let ask = seam.ask(stretch).expect("asked");
    assert_eq!(ask.before_ms, Some(first_trade - 1));
    assert_eq!(ask.span_ms, 7 * MINUTE);
    seam.sent(ask);
    assert_eq!(seam.ask(stretch), None, "one out");
    assert!(seam.take_reply(minutes(DAY, 7), OhlcvSlice::Last { complete: true }));
    assert_eq!(seam.ask(stretch), None, "covered");
    let held = seam.minutes().expect("an answer");
    assert_eq!(held.candles.len(), 7);
    assert_eq!(
        held.answer,
        MinutesAnswer::Covers {
            from_ms: DAY,
            until_ms: first_trade
        }
    );
}

#[test]
fn a_short_answer_is_asked_again_once() {
    let stretch = Some((DAY, DAY + 7 * MINUTE));
    let short = OhlcvSlice::Last { complete: false };
    let mut seam = SeamMinutes::default();
    for _ in 0..SEAM_MINUTES_ASKS {
        let ask = seam.ask(stretch).expect("asked");
        seam.sent(ask);
        seam.take_reply(minutes(DAY, 3), short);
    }
    assert_eq!(seam.ask(stretch), None, "the bar stays labelled partial");
    assert_eq!(
        seam.minutes().map(|held| held.answer),
        Some(MinutesAnswer::Short)
    );
}

#[test]
fn a_seam_moved_back_lets_go_of_the_minutes_it_no_longer_reads() {
    let complete = OhlcvSlice::Last { complete: true };
    let mut seam = SeamMinutes::default();
    let today = seam.ask(Some((DAY, DAY + 7 * MINUTE))).expect("asked");
    seam.sent(today);
    seam.take_reply(minutes(DAY, 7), complete);
    let yesterday = (DAY - DAY_MS, DAY - DAY_MS + 5 * MINUTE);
    let ask = seam.ask(Some(yesterday)).expect("a new stretch");
    seam.sent(ask);
    assert!(seam.minutes().is_none(), "nothing vouched for yet");
    seam.take_reply(minutes(yesterday.0, 5), complete);
    let held = seam.minutes().expect("an answer");
    assert_eq!(held.candles.len(), 5, "today's minutes went");
}
