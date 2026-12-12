use super::*;

const FEB_2024_MS: i64 = 19_754 * DAY_MS;
const MAR_2024_MS: i64 = 19_783 * DAY_MS;

#[test]
fn a_month_steps_to_the_next_calendar_month_in_both_directions() {
    let law = TimeBucketLaw::of(CALENDAR_MONTH_MS).unwrap();
    assert_eq!(law, TimeBucketLaw::Months(1));
    assert!(law.is_calendar());
    let mid_feb = FEB_2024_MS + 10 * DAY_MS + 5;
    assert_eq!(law.start(mid_feb), FEB_2024_MS);
    assert_eq!(law.end(FEB_2024_MS), MAR_2024_MS, "a leap February");
    assert_eq!(law.step(mid_feb, 1), MAR_2024_MS);
    assert_eq!(law.step(MAR_2024_MS, -1), FEB_2024_MS);
    assert_eq!(law.step(FEB_2024_MS, 0), FEB_2024_MS);
    assert_eq!(law.index(MAR_2024_MS) - law.index(mid_feb), 1);
    let week = TimeBucketLaw::of(WEEK_MS).unwrap();
    assert!(week.is_calendar());
    // 1970-01-05 was the first Monday after the epoch.
    assert_eq!(week.step(0, 1), 4 * DAY_MS);
    assert_eq!(week.step(0, -1), -10 * DAY_MS);
    assert!(!TimeBucketLaw::of(DAY_MS).unwrap().is_calendar());
    assert_eq!(TimeBucketLaw::of(0), None);
}

/// The resolved law and the free functions are one law: every shape,
/// across the epoch, a leap day and a negative timestamp.
#[test]
fn the_resolved_law_agrees_with_the_free_functions() {
    let intervals = [1_000, 60_000, DAY_MS, 2 * DAY_MS, WEEK_MS, 2 * WEEK_MS]
        .into_iter()
        .chain((1..=MAX_CALENDAR_MONTHS).map(|months| months * CALENDAR_MONTH_MS));
    for interval in intervals {
        let law = TimeBucketLaw::of(interval).unwrap();
        for time in (-40..800).map(|day| day * DAY_MS / 3 + FEB_2024_MS * (day % 2)) {
            let start = time_bucket_start(time, interval);
            assert_eq!(law.start(time), start, "{interval} at {time}");
            assert_eq!(law.end(start), time_bucket_end(start, interval));
            assert!(
                start <= time && time < law.end(start),
                "{interval} at {time}"
            );
        }
    }
}

#[test]
fn the_month_unit_collides_with_no_shorter_unit_below_a_year() {
    for months in 1..=MAX_CALENDAR_MONTHS {
        let ms = months * CALENDAR_MONTH_MS;
        assert_ne!(ms % DAY_MS, 0, "{months}mo is not a whole number of days");
        assert_ne!(
            ms % 3_600_000,
            0,
            "{months}mo is not a whole number of hours"
        );
    }
}
