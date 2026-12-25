use super::*;

fn utc() -> TzOffset {
    TzOffset::new(0)
}

/// The user's own timezone — every off-by-one this module could have
/// shows up here first.
fn sao_paulo() -> TzOffset {
    TzOffset::new(-180)
}

fn trade(closed_ms: i64, pnl: i64) -> ClosedTrade {
    ClosedTrade::new(
        quantick_engine::Side::Buy,
        Decimal::ONE,
        Decimal::from(100),
        Decimal::from(100) + Decimal::from(pnl),
        closed_ms - 1_000,
        closed_ms,
    )
}

#[test]
fn the_day_index_counts_by_the_closing_day_in_the_display_timezone() {
    let day = CivilDate::from_ymd(2026, 8, 17);
    let trades = [
        trade(day.start_ms(sao_paulo()) + 3_600_000, 10),
        trade(day.end_ms(sao_paulo()) - 1, -4),
        // 00:30 local on the next day — a different cell.
        trade(day.end_ms(sao_paulo()) + 1_800_000, 7),
    ];
    let index = DayIndex::build(trades.iter().enumerate(), sao_paulo());
    assert_eq!(index.len(), 2);
    let stat = index.stat(day).expect("the 17th holds trades");
    assert_eq!(stat.trades, 2);
    assert_eq!(stat.wins, 1);
    assert_eq!(stat.net, Decimal::from(6));
    assert_eq!(index.first(), Some(day));
    assert_eq!(index.last(), Some(day.offset_days(1)));
    assert_eq!(
        index.stat(day.offset_days(-1)),
        None,
        "a quiet day is empty"
    );
}

#[test]
fn the_same_trades_land_on_different_days_under_a_different_timezone() {
    let boundary = CivilDate::from_ymd(2026, 8, 18).start_ms(utc()) + 60 * 60_000;
    let trades = [trade(boundary, 5)];
    assert_eq!(
        DayIndex::build(trades.iter().enumerate(), utc())
            .first()
            .map(CivilDate::iso),
        Some("2026-08-18".to_owned())
    );
    assert_eq!(
        DayIndex::build(trades.iter().enumerate(), sao_paulo())
            .first()
            .map(CivilDate::iso),
        Some("2026-08-17".to_owned()),
        "the index must be rebuilt when the display timezone moves"
    );
}

#[test]
fn one_click_picks_a_day_and_filters_to_it() {
    let day = CivilDate::from_ymd(2026, 8, 12);
    let selection = DaySelection::None.click(day);
    assert_eq!(selection, DaySelection::Anchor(day));
    let range = selection.range().expect("one day is still a filter");
    assert_eq!(range.days(), 1);
    assert_eq!(range.label(), "2026-08-12");
}

#[test]
fn a_second_click_makes_a_range_in_either_direction() {
    let earlier = CivilDate::from_ymd(2026, 8, 12);
    let later = CivilDate::from_ymd(2026, 8, 17);
    let forwards = DaySelection::None.click(earlier).click(later);
    let backwards = DaySelection::None.click(later).click(earlier);
    assert_eq!(forwards, backwards, "click order must not change the span");
    let range = forwards.range().expect("a closed span");
    assert_eq!(range.label(), "2026-08-12 to 2026-08-17");
    assert_eq!(range.days(), 6, "both ends counted");
}

#[test]
fn clicking_the_picked_day_again_clears_the_filter() {
    let day = CivilDate::from_ymd(2026, 8, 12);
    assert_eq!(DaySelection::None.click(day).click(day), DaySelection::None);
    assert!(DaySelection::None.click(day).click(day).range().is_none());
}

#[test]
fn clicking_inside_a_closed_range_starts_a_new_pick() {
    let start = CivilDate::from_ymd(2026, 8, 12);
    let end = CivilDate::from_ymd(2026, 8, 17);
    let middle = CivilDate::from_ymd(2026, 8, 14);
    let restarted = DaySelection::None.click(start).click(end).click(middle);
    assert_eq!(restarted, DaySelection::Anchor(middle));
}

#[test]
fn selection_membership_matches_the_range_it_reports() {
    let selection = DaySelection::None
        .click(CivilDate::from_ymd(2026, 8, 12))
        .click(CivilDate::from_ymd(2026, 8, 17));
    assert!(selection.contains(CivilDate::from_ymd(2026, 8, 12)));
    assert!(selection.contains(CivilDate::from_ymd(2026, 8, 14)));
    assert!(selection.contains(CivilDate::from_ymd(2026, 8, 17)));
    assert!(!selection.contains(CivilDate::from_ymd(2026, 8, 11)));
    assert!(!selection.contains(CivilDate::from_ymd(2026, 8, 18)));
}

fn nov(day: i64) -> CivilDate {
    CivilDate::from_ymd(2026, 11, day)
}

fn picked(pick: &DayPick) -> Vec<i64> {
    pick.days.iter().map(|day| day.ymd().2).collect()
}

#[test]
fn a_click_toggles_one_day_and_a_second_click_takes_it_out() {
    let mut pick = DayPick::default();
    pick.click(nov(24), false);
    pick.click(nov(12), false);
    assert_eq!(
        picked(&pick),
        [12, 24],
        "kept in day order, not click order"
    );
    pick.click(nov(24), false);
    assert_eq!(picked(&pick), [12]);
    pick.click(nov(12), false);
    assert!(pick.days.is_empty(), "the grid is its own undo");
}

#[test]
fn shift_click_adds_every_day_from_the_last_click_in_either_direction() {
    let mut forwards = DayPick::default();
    forwards.click(nov(20), false);
    forwards.click(nov(24), true);
    assert_eq!(picked(&forwards), [20, 21, 22, 23, 24]);
    let mut backwards = DayPick::default();
    backwards.click(nov(24), false);
    backwards.click(nov(20), true);
    assert_eq!(backwards.days, forwards.days, "direction does not matter");
    // The anchor moves with every click: the next range starts at the 20th.
    backwards.click(nov(18), true);
    assert_eq!(picked(&backwards), [18, 19, 20, 21, 22, 23, 24]);
}

#[test]
fn shift_click_never_removes_and_starts_alone_without_an_anchor() {
    let mut pick = DayPick::default();
    pick.click(nov(25), true);
    assert_eq!(picked(&pick), [25], "nothing clicked yet: just that day");
    pick.click(nov(22), false);
    pick.click(nov(22), false);
    assert_eq!(
        picked(&pick),
        [25],
        "the 22nd toggled out, still the anchor"
    );
    pick.click(nov(24), true);
    assert_eq!(picked(&pick), [22, 23, 24, 25], "a range only ever adds");
}

#[test]
fn a_preset_or_call_replaces_the_set_and_anchors_on_its_newest_day() {
    let mut pick = DayPick::of(DayPreset::ThisWeek.days(nov(25)));
    assert_eq!(picked(&pick), [23, 24, 25], "Mon 23 through Wed 25");
    pick.click(nov(20), true);
    assert_eq!(picked(&pick), (20..=25).collect::<Vec<_>>());
}

#[test]
fn presets_end_on_the_today_they_are_told() {
    let today = nov(25);
    let days = |preset: DayPreset| {
        preset
            .days(today)
            .iter()
            .map(CivilDate::iso)
            .collect::<Vec<_>>()
    };
    assert_eq!(days(DayPreset::Today), ["2026-11-25"]);
    assert_eq!(days(DayPreset::Yesterday), ["2026-11-24"]);
    assert_eq!(
        DayPreset::ThisMonth.days(today),
        DaySet::span(nov(1), today)
    );
    // A Monday's week is that one day; a Sunday's is the whole week.
    assert_eq!(DayPreset::ThisWeek.days(nov(23)).len(), 1);
    assert_eq!(
        DayPreset::ThisWeek.days(nov(29)),
        DaySet::span(nov(23), nov(29))
    );
    assert_eq!(
        DayPreset::ThisMonth
            .days(CivilDate::from_ymd(2027, 1, 1))
            .len(),
        1,
        "the 1st of a month is a one-day month so far"
    );
}

#[test]
fn the_label_joins_a_span_with_to_and_lists_a_sparse_set() {
    assert_eq!(
        DaySet::span(nov(24), nov(25)).label(),
        "Nov 24 to Nov 25 · 2 days"
    );
    assert_eq!(
        DaySet::span(nov(20), nov(25)).label(),
        "Nov 20 to Nov 25 · 6 days"
    );
    assert_eq!(DaySet::single(nov(24)).label(), "Nov 24 · 1 day");
    let mut sparse = DaySet::span(nov(24), nov(25));
    sparse.toggle(nov(12));
    assert_eq!(sparse.label(), "Nov 12, Nov 24, Nov 25 · 3 days");
    let mut long = DaySet::span(nov(2), nov(6));
    for day in [10, 12, 14, 16] {
        long.toggle(nov(day));
    }
    assert_eq!(long.label(), "Nov 2 to Nov 6, Nov 10, Nov 12, … · 9 days");
    let across = DaySet::span(
        CivilDate::from_ymd(2026, 12, 31),
        CivilDate::from_ymd(2027, 1, 1),
    );
    assert_eq!(across.label(), "Dec 31 2026 to Jan 1 2027 · 2 days");
}

#[test]
fn membership_breaks_where_the_display_timezone_sees_midnight() {
    let set = DaySet::span(nov(24), nov(25));
    let tz = sao_paulo();
    assert!(set.contains_ms(nov(24).start_ms(tz), tz));
    assert!(
        set.contains_ms(nov(25).end_ms(tz) - 1, tz),
        "23:59:59.999 of today"
    );
    assert!(!set.contains_ms(nov(24).start_ms(tz) - 1, tz));
    assert!(!set.contains_ms(nov(25).end_ms(tz), tz));
    // 01:30 UTC on the 26th is still the 25th in São Paulo, not in UTC.
    let late = nov(26).start_ms(utc()) + 90 * 60_000;
    assert!(set.contains_ms(late, tz));
    assert!(!set.contains_ms(late, utc()));
}

#[test]
fn a_day_list_is_read_strictly_and_bounded() {
    let set = DaySet::parse_list(&["2026-11-25", "2026-11-24", "2026-11-25"]).unwrap();
    assert_eq!(set, DaySet::span(nov(24), nov(25)), "duplicates collapse");
    assert_eq!(DaySet::parse_list::<&str>(&[]).unwrap(), DaySet::default());
    for refused in ["2026-11-31", "2026-11-5", "2026/11/25", "", "today"] {
        assert_eq!(
            DaySet::parse_list(&["2026-11-24", refused]),
            Err(DayListError::NotADate(refused.to_owned())),
            "{refused:?} refuses the whole list"
        );
    }
    let many: Vec<String> = (0..=MAX_LISTED_DAYS as i64)
        .map(|i| nov(1).offset_days(i).iso())
        .collect();
    assert_eq!(DaySet::parse_list(&many), Err(DayListError::TooMany));
    assert!(DaySet::parse_list(&many[..MAX_LISTED_DAYS]).is_ok());
    let mut past_the_cap = many.clone();
    past_the_cap.push("not a day".to_owned());
    assert_eq!(
        DaySet::parse_list(&past_the_cap),
        Err(DayListError::TooMany),
        "the read stops at the cap, before the entries after it"
    );
}

/// The cap counts days, not entries: a retry that names a day twice
/// is still the same quarter.
#[test]
fn the_day_cap_counts_distinct_days() {
    let mut repeated: Vec<String> = (0..MAX_LISTED_DAYS as i64)
        .map(|i| nov(1).offset_days(i).iso())
        .collect();
    repeated.extend(repeated.clone());
    let set = DaySet::parse_list(&repeated).unwrap();
    assert_eq!(set.len(), MAX_LISTED_DAYS);
}

/// An over-long entry is refused by its length and never echoed whole.
#[test]
fn an_over_long_entry_is_refused_without_its_text() {
    let long = format!("2026-11-24{}", "x".repeat(10_000));
    let error = DaySet::parse_list(&["2026-11-25", long.as_str()]).unwrap_err();
    assert_eq!(error, DayListError::TooLong(long.len()));
    let message = error.to_string();
    assert!(!message.contains("xxxx"), "{message}");
    assert!(message.len() < 80, "{message}");
    assert_eq!(
        DaySet::parse_list(&["2026-11-24 "]),
        Err(DayListError::TooLong(11))
    );
}

#[test]
fn a_hook_spec_reaches_days_spans_or_an_empty_open_grid() {
    assert_eq!(parse_days("1"), Some(DaySet::default()));
    assert_eq!(parse_days("2026-11-24"), Some(DaySet::single(nov(24))));
    assert_eq!(
        parse_days(" 2026-11-25..2026-11-24 "),
        Some(DaySet::span(nov(24), nov(25)))
    );
    let mut sparse = DaySet::span(nov(24), nov(25));
    sparse.toggle(nov(12));
    assert_eq!(
        parse_days("2026-11-12,2026-11-24..2026-11-25,2026-11-24"),
        Some(sparse)
    );
    for refused in [
        "",
        "0",
        "2026-11",
        "2026-13-01",
        "2026-02-30",
        "yesterday",
        "2026-11-12..",
        "2026-11-12,,2026-11-13",
    ] {
        assert_eq!(parse_days(refused), None, "{refused:?} must be refused");
    }
}

#[test]
fn the_ledger_face_counts_trades_and_the_report_face_fills_a_compact_net() {
    let stat = DayStat {
        trades: 3,
        wins: 2,
        net: Decimal::new(123_456, 1),
    };
    assert_eq!(DayFace::Trades.figure(&stat), "3");
    assert_eq!(DayFace::Net.figure(&stat), "+12k");
    assert!(!DayFace::Trades.fills_pick());
    assert!(DayFace::Net.fills_pick());
}
