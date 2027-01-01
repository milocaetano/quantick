use super::*;

const DAY: i64 = 20_400 * DAY_MS;

fn bars() -> [(i64, Decimal); 2] {
    [
        (DAY - DAY_MS, Decimal::from(75_100)),
        (DAY, Decimal::from(76_490)),
    ]
}

#[test]
fn a_read_sends_the_days_open_and_waits_for_the_next_midnight() {
    let (open, wait) = after_read(bars(), DAY + 1_000, DAY + 3_000);
    assert_eq!(open, Some((DAY, Decimal::from(76_490))));
    let until = DAY + DAY_MS + DAY_ROLL_GRACE_MS;
    assert_eq!(wait, Duration::from_millis((until - DAY - 3_000) as u64));
    assert_eq!(
        after_read([bars()[0]], DAY + 1_000, DAY + 3_000),
        (None, DAY_OPEN_RETRY),
        "yesterday's is no reference"
    );
}

#[test]
fn a_read_straddling_utc_midnight_sends_nothing_and_reads_again_at_once() {
    assert_eq!(
        after_read(bars(), DAY - 100, DAY + 400),
        (None, Duration::ZERO)
    );
}
