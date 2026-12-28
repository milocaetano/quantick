use super::*;

#[test]
fn label_formats_sign_hours_and_minutes() {
    assert_eq!(TzOffset::new(0).label(), "UTC");
    assert_eq!(TzOffset::new(-180).label(), "UTC-03:00");
    assert_eq!(TzOffset::new(330).label(), "UTC+05:30");
    assert_eq!(TzOffset::new(345).label(), "UTC+05:45");
    assert_eq!(TzOffset::new(840).label(), "UTC+14:00");
}

#[test]
fn offset_ms_scales_minutes() {
    assert_eq!(TzOffset::new(-180).offset_ms(), -10_800_000);
    assert_eq!(TzOffset::new(0).offset_ms(), 0);
    assert_eq!(TzOffset::new(330).offset_ms(), 19_800_000);
}

#[test]
fn default_is_utc_minus_three() {
    assert_eq!(TzOffset::default(), TzOffset::new(-180));
    assert_eq!(TzOffset::default().label(), "UTC-03:00");
}

#[test]
fn all_offsets_are_sorted_and_include_utc_and_home() {
    for pair in TzOffset::ALL.windows(2) {
        assert!(pair[0].minutes < pair[1].minutes, "ALL must be ascending");
    }
    assert!(TzOffset::ALL.contains(&TzOffset::new(0)), "UTC present");
    assert!(
        TzOffset::ALL.contains(&TzOffset::default()),
        "home zone present"
    );
}

fn utc() -> TzOffset {
    TzOffset::new(0)
}

/// The trader's own timezone — every off-by-one this module could have
/// shows up here first.
fn sao_paulo() -> TzOffset {
    TzOffset::new(-180)
}

/// Travelled here with `fmt_offset_minute`: the curve's hover stamp
/// and the ledger's rows must read on one clock, and that clock is
/// this module's.
#[test]
fn display_stamps_read_on_the_display_clock() {
    assert_eq!(
        fmt_offset_minute(1_773_666_068_000, utc()),
        "2026-03-16 13:01"
    );
    assert_eq!(
        fmt_offset_minute(1_773_666_068_000, sao_paulo()),
        "2026-03-16 10:01",
        "the curve's stamp reads on the display clock"
    );
}

/// 2026-09-27 00:00 UTC.
const SEP_27_UTC_MS: i64 = 1_790_467_200_000;
const HOUR_MS: i64 = 3_600_000;

fn hourly(from_ms: i64, count: usize) -> impl Iterator<Item = (usize, i64)> + Clone {
    (0..count).map(move |slot| (slot, from_ms + slot as i64 * HOUR_MS))
}

#[test]
fn a_day_start_is_the_first_bar_on_a_new_local_date() {
    // Hourly bars from 22:00 to 04:00 UTC.
    let bars = hourly(SEP_27_UTC_MS - 2 * HOUR_MS, 7);
    assert_eq!(
        day_starts(bars.clone(), utc()),
        vec![(2, CivilDate::from_ymd(2026, 9, 27))],
        "UTC midnight falls on the third bar"
    );
    // São Paulo, three hours behind, is still on the 26th for all of them
    // until 03:00 UTC.
    assert_eq!(
        day_starts(bars, sao_paulo()),
        vec![(5, CivilDate::from_ymd(2026, 9, 27))],
        "the display clock, not UTC, decides the day"
    );
}

#[test]
fn the_first_item_seeds_and_is_never_a_day_start() {
    assert!(day_starts([(4, SEP_27_UTC_MS)], utc()).is_empty());
    assert!(day_starts(std::iter::empty(), utc()).is_empty());
}

#[test]
fn a_gap_over_missing_days_marks_the_next_bar_with_its_own_date() {
    // Friday evening, then Monday morning: one mark, dated Monday.
    let friday = SEP_27_UTC_MS - 2 * DAY_MS + 20 * HOUR_MS;
    let monday = SEP_27_UTC_MS + DAY_MS + 9 * HOUR_MS;
    assert_eq!(
        day_starts([(10, friday), (11, friday + HOUR_MS), (12, monday)], utc()),
        vec![(12, CivilDate::from_ymd(2026, 9, 28))]
    );
}

#[test]
fn bars_within_one_day_have_no_day_start() {
    assert!(day_starts(hourly(SEP_27_UTC_MS, 24), utc()).is_empty());
}

#[test]
fn civil_days_round_trip_through_the_epoch_and_back() {
    for day in [
        -800_000_i64,
        -100_000,
        -1,
        0,
        1,
        59,
        60,
        11_016,
        19_952,
        2_000_000,
    ] {
        let (year, month, date) = civil_from_days(day);
        assert_eq!(
            days_from_civil(year, month, date),
            day,
            "{year:04}-{month:02}-{date:02} must come back to day {day}"
        );
    }
    assert_eq!(civil_from_days(0), (1970, 1, 1));
    assert_eq!(civil_from_days(-1), (1969, 12, 31));
    for (year, month, date) in [(2000, 3, 1), (2028, 2, 29), (2100, 3, 1)] {
        let day = days_from_civil(year, month, date);
        assert_eq!(
            civil_from_days(day),
            (year, month, date),
            "{year}-{month}-{date}"
        );
    }
}

#[test]
fn a_date_knows_its_own_midnight_bounds() {
    let date = CivilDate::from_ymd(2026, 8, 17);
    assert_eq!(date.iso(), "2026-08-17");
    assert_eq!(date.end_ms(utc()) - date.start_ms(utc()), DAY_MS);
    // The last millisecond of the day is inside; the next is not.
    let range = DateRange {
        start: date,
        end: date,
    };
    assert!(range.contains_ms(date.end_ms(utc()) - 1, utc()));
    assert!(!range.contains_ms(date.end_ms(utc()), utc()));
    assert!(range.contains_ms(date.start_ms(utc()), utc()));
    assert!(!range.contains_ms(date.start_ms(utc()) - 1, utc()));
}

#[test]
fn a_late_utc_print_belongs_to_the_previous_day_in_sao_paulo() {
    // 2026-08-18T01:30:00Z is 2026-08-17T22:30 local at UTC-03:00.
    let timestamp = CivilDate::from_ymd(2026, 8, 18).start_ms(utc()) + 90 * 60_000;
    assert_eq!(CivilDate::from_ms(timestamp, utc()).iso(), "2026-08-18");
    assert_eq!(
        CivilDate::from_ms(timestamp, sao_paulo()).iso(),
        "2026-08-17",
        "the calendar must highlight the day the trader saw on the clock"
    );
}

#[test]
fn month_paging_never_lands_on_a_day_the_month_does_not_have() {
    let january_31 = CivilDate::from_ymd(2026, 1, 31);
    assert_eq!(january_31.offset_months(1).iso(), "2026-02-01");
    assert_eq!(january_31.offset_months(-1).iso(), "2025-12-01");
    assert_eq!(january_31.offset_months(12).iso(), "2027-01-01");
    assert_eq!(january_31.offset_months(-13).iso(), "2024-12-01");
}

#[test]
fn weekdays_start_on_monday() {
    // 2026-08-17 is a Monday.
    assert_eq!(CivilDate::from_ymd(2026, 8, 17).weekday(), 0);
    assert_eq!(CivilDate::from_ymd(2026, 8, 23).weekday(), 6);
    assert_eq!(CivilDate::from_ymd(1970, 1, 1).weekday(), 3, "a Thursday");
    assert_eq!(CivilDate::from_ymd(1969, 12, 28).weekday(), 6, "a Sunday");
}

#[test]
fn a_range_contains_every_millisecond_of_both_end_days() {
    let range = DateRange::new(
        CivilDate::from_ymd(2026, 8, 12),
        CivilDate::from_ymd(2026, 8, 17),
    );
    assert!(range.contains_ms(range.start.start_ms(sao_paulo()), sao_paulo()));
    assert!(range.contains_ms(range.end.end_ms(sao_paulo()) - 1, sao_paulo()));
    assert!(!range.contains_ms(range.start.start_ms(sao_paulo()) - 1, sao_paulo()));
    assert!(!range.contains_ms(range.end.end_ms(sao_paulo()), sao_paulo()));
}

#[test]
fn dates_print_the_way_every_surface_reads_them() {
    let date = CivilDate::from_ymd(2026, 8, 17);
    assert_eq!(date.iso(), "2026-08-17");
    assert_eq!(date.short(), "17 Aug");
    assert_eq!(date.long(), "Mon 17 Aug 2026");
}

#[test]
fn a_symbol_names_a_folder_it_cannot_escape() {
    assert_eq!(sanitize_symbol("WDO$"), "WDO$");
    assert_eq!(sanitize_symbol("BTCUSDT"), "BTCUSDT");
    assert_eq!(sanitize_symbol("../evil"), ".._evil");
    assert_eq!(sanitize_symbol(""), "_");
}

#[test]
fn a_clock_is_written_in_the_display_timezone() {
    let tz = TzOffset::new(-180);
    assert_eq!(fmt_clock(0, tz, ClockPrecision::Second), "21:00:00");
    assert_eq!(fmt_clock(3_723_000, tz, ClockPrecision::Minute), "22:02");
}

#[test]
fn a_duration_counts_whole_seconds_and_grows_an_hour_field() {
    for (ms, text) in [
        (-5, "00:00"),
        (52_999, "00:52"),
        (60_000, "01:00"),
        (3_599_999, "59:59"),
        (3_852_000, "1:04:12"),
    ] {
        assert_eq!(fmt_duration(ms), text);
    }
}

#[test]
fn an_iso_date_is_read_only_with_a_four_digit_year() {
    for text in ["2026-12-16", "0999-12-16", "9999-12-31"] {
        let read = parse_iso_date(text).map(CivilDate::iso);
        assert_eq!(read.as_deref(), Some(text));
    }
    for text in [
        "20261-12-16",
        "9223372036854775807-01-01",
        "999-12-16",
        "+2026-12-16",
        "-2026-12-16",
        "+999-12-16",
    ] {
        assert_eq!(parse_iso_date(text), None, "{text}");
    }
}

/// Written back, every time of day is five characters, so it compares in order.
#[test]
fn a_time_of_day_reads_as_typed_and_is_written_one_way() {
    let written = |typed: &str| parse_time_of_day(typed).map(fmt_time_of_day);
    for (typed, want) in [
        ("00:00", Some("00:00")),
        ("9:30", Some("09:30")),
        (" 12:00 ", Some("12:00")),
        ("23:59", Some("23:59")),
        ("24:00", None),
        ("25:00", None),
        // Its minutes are more than fit.
        ("2000:00", None),
        ("12:60", None),
        ("noon", None),
        ("12", None),
        ("", None),
    ] {
        assert_eq!(written(typed).as_deref(), want, "{typed:?}");
    }
}
