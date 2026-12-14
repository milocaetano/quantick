use super::*;

const DAY: i64 = 20_400 * UTC_DAY_MS;

fn daily(open_time: i64, open: &str) -> Bar {
    let price: Decimal = open.parse().expect("a decimal");
    Bar {
        open_time,
        close_time: open_time + UTC_DAY_MS - 1,
        open: price,
        high: price,
        low: price,
        close: price,
        buy_volume: Decimal::ZERO,
        sell_volume: Decimal::ZERO,
        trade_count: 1,
    }
}

#[test]
fn the_open_is_the_candle_that_starts_the_day() {
    let bars = [daily(DAY - UTC_DAY_MS, "75100.5"), daily(DAY, "76490.01")];
    assert_eq!(open_of_day(&bars, DAY), "76490.01".parse().ok());
    assert_eq!(
        open_of_day(&bars[..1], DAY),
        None,
        "yesterday's is no reference"
    );
    assert_eq!(open_of_day(&[], DAY), None);
}

#[test]
fn a_read_sends_the_days_open_and_waits_for_the_next_midnight() {
    let bars = [daily(DAY, "76490.01")];
    let (open, wait) = after_read(&bars, DAY + 1_000, DAY + 3_000);
    assert_eq!(
        open,
        Some(DayReference::daily_open(DAY, "76490.01".parse().unwrap()))
    );
    let until = DAY + UTC_DAY_MS + DAY_ROLL_GRACE_MS;
    assert_eq!(wait, Duration::from_millis((until - DAY - 3_000) as u64));
    assert_eq!(
        after_read(&[], DAY + 1_000, DAY + 3_000),
        (None, DAY_OPEN_RETRY)
    );
}

/// Asked at 23:59:59.900 UTC, answered at 00:00:00.400: the answer is
/// yesterday's open, and a day's sleep on it would leave the new day
/// without one.
#[test]
fn a_read_straddling_utc_midnight_sends_nothing_and_reads_again_at_once() {
    let bars = [daily(DAY - UTC_DAY_MS, "75100.5"), daily(DAY, "76490.01")];
    assert_eq!(
        after_read(&bars, DAY - 100, DAY + 400),
        (None, Duration::ZERO)
    );
    let (open, wait) = after_read(&bars, DAY + 401, DAY + 900);
    assert_eq!(open.map(|day| day.from_ms), Some(DAY), "the new day's open");
    assert!(wait > Duration::from_secs(86_000));
}

#[test]
fn the_next_open_is_read_just_after_the_next_utc_midnight() {
    assert_eq!(next_read_ms(DAY + 10), DAY + UTC_DAY_MS + DAY_ROLL_GRACE_MS);
    assert_eq!(
        next_read_ms(DAY + UTC_DAY_MS - 1),
        DAY + UTC_DAY_MS + DAY_ROLL_GRACE_MS
    );
}
