use super::*;

const DAY: i64 = 20_400 * DAY_MS;

fn daily(open_time_ms: i64, open: i64) -> PluginCandleWire {
    let price = Decimal::from(open);
    PluginCandleWire {
        open_time_ms,
        close_time_ms: open_time_ms + DAY_MS - 1,
        open: price,
        high: price,
        low: price,
        close: price,
        volume: Decimal::ONE,
        buy_volume: None,
        sell_volume: None,
        trade_count: None,
    }
}

#[test]
fn a_read_sends_the_days_open_and_waits_for_the_next_midnight() {
    let bars = [daily(DAY - DAY_MS, 75_100), daily(DAY, 76_490)];
    let (open, wait) = after_read(&bars, DAY + 1_000, DAY + 3_000);
    assert_eq!(open, Some((DAY, Decimal::from(76_490))));
    let until = DAY + DAY_MS + DAY_ROLL_GRACE_MS;
    assert_eq!(wait, Duration::from_millis((until - DAY - 3_000) as u64));
    assert_eq!(
        after_read(&bars[..1], DAY + 1_000, DAY + 3_000),
        (None, DAY_OPEN_RETRY),
        "yesterday's is no reference"
    );
}

#[test]
fn a_read_straddling_utc_midnight_sends_nothing_and_reads_again_at_once() {
    let bars = [daily(DAY - DAY_MS, 75_100), daily(DAY, 76_490)];
    assert_eq!(
        after_read(&bars, DAY - 100, DAY + 400),
        (None, Duration::ZERO)
    );
}
