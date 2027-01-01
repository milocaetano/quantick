use super::*;

use crate::scratch::ScratchDir;

const CONTEXT: &str = "\
# quantick-context 1
# symbol=WINJ26
# timezone=-03:00
# interval_ms=60000
Date,Time,Open,High,Low,Close,Volume
2026-03-13,17:00:00.000,181900,182000,181850,181950,4200
";

#[test]
fn a_context_file_beside_the_tape_is_loaded_with_it() {
    let scratch = ScratchDir::new("session-context");
    let tape = scratch.write("WINJ26/20260316.csv", SAMPLE);
    scratch.write("WINJ26/20260316.context.csv", CONTEXT);

    let session = Session::load(&tape, ParseOptions::default()).unwrap();
    let context = session
        .context
        .as_ref()
        .expect("the sibling file is picked up");
    assert_eq!(context.bars.len(), 1);
    assert_eq!(context.interval_ms, 60_000);
    assert!(session.context_problem.is_none());
    // The context sits before the tape, which is the whole point of it.
    assert!(context.end_ms().unwrap() < session.start_ms());
}

#[test]
fn a_session_with_no_context_file_loads_unchanged() {
    let scratch = ScratchDir::new("session-no-context");
    let tape = scratch.write("WINJ26/20260316.csv", SAMPLE);

    let session = Session::load(&tape, ParseOptions::default()).unwrap();
    assert!(session.context.is_none(), "absent is not a problem");
    assert!(session.context_problem.is_none());
    assert_eq!(session.trades.len(), 2);
}

#[test]
fn a_broken_context_never_costs_the_trader_the_session() {
    let scratch = ScratchDir::new("session-bad-context");
    let tape = scratch.write("WINJ26/20260316.csv", SAMPLE);
    // No `# interval_ms=`, so the candles cannot be folded to anything.
    scratch.write(
        "WINJ26/20260316.context.csv",
        "Date,Time,Open,High,Low,Close,Volume\n",
    );

    let session = Session::load(&tape, ParseOptions::default()).expect("the tape still plays");
    assert_eq!(session.trades.len(), 2);
    assert!(session.context.is_none());
    let problem = session
        .context_problem
        .expect("and the interface can say why the space is blank");
    assert!(!problem.advice().is_empty());
}

/// A tape carrying the `Bid`/`Ask` columns, for the quote-alignment rule.
const QUOTED: &str = "\
# quantick-replay 1
# symbol=WINJ26
# timezone=-03:00
Date,Time,Price,Bid,Ask,Volume,Side
2026-03-16,10:00:00.000,182035,182030,182040,12,B
2026-03-16,10:00:02.500,182040,182035,182045,3,B
";

const SAMPLE: &str = "\
# quantick-replay 1
# symbol=WINJ26
# timezone=-03:00
Date,Time,Price,Volume,Side
2026-03-16,10:00:00.000,182035,12,B
2026-03-16,10:00:02.500,182040,3,B
";

#[test]
fn session_dates_parse_both_spellings() {
    assert_eq!(
        SessionDate::parse("20260316"),
        Some(SessionDate {
            year: 2026,
            month: 3,
            day: 16
        })
    );
    assert_eq!(
        SessionDate::parse("2026-03-16").map(SessionDate::label),
        Some("2026-03-16".to_string())
    );
    assert_eq!(SessionDate::parse("2026031"), None);
    assert_eq!(SessionDate::parse("20261316"), None);
    assert_eq!(SessionDate::parse("session"), None);
}

#[test]
fn symbol_and_date_come_from_the_folder_layout() {
    let path = Path::new("replay/WINJ26/20260316.csv");
    assert_eq!(symbol_from_path(path).as_deref(), Some("WINJ26"));
    assert_eq!(
        date_from_path(path).map(SessionDate::label).as_deref(),
        Some("2026-03-16")
    );
}

#[test]
fn symbol_and_date_come_from_a_flat_file_name() {
    let path = Path::new("replay/WINJ26-20260316.csv");
    assert_eq!(symbol_from_path(path).as_deref(), Some("WINJ26"));
    assert_eq!(
        date_from_path(path).map(SessionDate::label).as_deref(),
        Some("2026-03-16")
    );
    let underscore = Path::new("replay/WDO$-20260317.csv");
    assert_eq!(symbol_from_path(underscore).as_deref(), Some("WDO$"));
}

#[test]
fn a_session_exposes_its_span_and_label() {
    let path = Path::new("replay/WINJ26/20260316.csv");
    let session = Session::from_text(path, SAMPLE, ParseOptions::default()).unwrap();
    assert_eq!(session.symbol, "WINJ26");
    assert_eq!(session.trades.len(), 2);
    assert_eq!(session.span_ms(), 2_500);
    assert_eq!(session.label(), "WINJ26 · 2026-03-16");
    assert_eq!(session.timezone().minutes(), -180);
}

#[test]
fn the_metadata_symbol_wins_over_the_folder_name() {
    let path = Path::new("replay/renamed-folder/20260316.csv");
    let session = Session::from_text(path, SAMPLE, ParseOptions::default()).unwrap();
    assert_eq!(session.symbol, "WINJ26");
}

#[test]
fn a_format_error_keeps_the_file_and_the_line() {
    let path = Path::new("replay/WINJ26/20260316.csv");
    let err = Session::from_text(path, "Date,Time,Price\n", ParseOptions::default()).unwrap_err();
    assert_eq!(err.path(), path);
    assert!(err.to_string().contains("20260316.csv"), "{err}");
    assert!(!err.advice().is_empty());
}

/// A two-print tape for `date`, an ISO day, on a B3 clock.
fn tape(date: &str, price: u32) -> String {
    named_tape("WINJ26", date, price)
}

/// The same, for a stated instrument.
fn named_tape(symbol: &str, date: &str, price: u32) -> String {
    let mut text = format!("# quantick-replay 1\n# symbol={symbol}\n# timezone=-03:00\n");
    text.push_str("Date,Time,Price,Volume,Side\n");
    text.push_str(&format!("{date},09:00:00.000,{price},1,B\n"));
    text.push_str(&format!("{date},17:00:00.000,{price},2,S\n"));
    text
}

#[test]
fn the_day_before_is_the_newest_tape_that_sits_before_this_one() {
    let scratch = ScratchDir::new("day-before-pick");
    scratch.write("WINJ26/20260313.csv", &tape("2026-03-13", 181_000));
    scratch.write("WINJ26/20260312.csv", &tape("2026-03-12", 180_000));
    let monday = scratch.write("WINJ26/20260316.csv", &tape("2026-03-16", 182_000));
    // Not a tape: the run-up beside Monday must never be taken for one.
    scratch.write("WINJ26/20260316.context.csv", CONTEXT);

    let picked = day_before_path(&monday).expect("Friday is the session before Monday");
    assert_eq!(picked.file_name().unwrap(), "20260313.csv");
}

/// The flat layout the library also accepts puts every contract in one
/// folder. Joining the newest earlier file there would open a WIN chart on
/// WDO's order flow — two prices two orders of magnitude apart drawn as one
/// series, with a badge saying it belongs.
#[test]
fn only_the_same_instrument_is_the_day_before() {
    let scratch = ScratchDir::new("day-before-symbol");
    scratch.write(
        "WDOV26-20260313.csv",
        &named_tape("WDOV26", "2026-03-13", 5_700),
    );
    scratch.write(
        "WINV26-20260312.csv",
        &named_tape("WINV26", "2026-03-12", 181_000),
    );
    let monday = scratch.write(
        "WINV26-20260316.csv",
        &named_tape("WINV26", "2026-03-16", 182_000),
    );

    let picked = day_before_path(&monday).expect("WIN's own Thursday");
    assert_eq!(
        picked.file_name().unwrap(),
        "WINV26-20260312.csv",
        "the nearer file is another contract's"
    );
}

/// The metadata block outranks the file name, so a file named for this
/// contract can still hold another's prints. The join is the last place
/// that can catch it.
#[test]
fn a_tape_that_holds_another_contract_is_refused_at_the_join() {
    let scratch = ScratchDir::new("day-before-symbol-lies");
    scratch.write(
        "WINV26/20260313.csv",
        &named_tape("WDOV26", "2026-03-13", 5_700),
    );
    let monday = scratch.write(
        "WINV26/20260316.csv",
        &named_tape("WINV26", "2026-03-16", 182_000),
    );

    let session = Session::load_with_day_before(&monday, ParseOptions::default()).unwrap();
    assert!(session.day_before.is_none(), "not this instrument's day");
    assert_eq!(session.trades.len(), 2, "and Monday still plays");
    let problem = session.day_before_problem.expect("and it says so");
    assert!(problem.detail.contains("WDOV26"), "{problem:?}");
}

/// `read_dir` yields in filesystem order. A folder holding both spellings
/// of one day must still join the same file on every machine.
#[test]
fn a_tie_between_two_spellings_of_a_day_is_broken_the_same_way_everywhere() {
    let scratch = ScratchDir::new("day-before-tie");
    scratch.write(
        "WINJ26/20260313.csv",
        &named_tape("WINJ26", "2026-03-13", 181_000),
    );
    scratch.write(
        "WINJ26/WINJ26-20260313.csv",
        &named_tape("WINJ26", "2026-03-13", 181_000),
    );
    let monday = scratch.write(
        "WINJ26/20260316.csv",
        &named_tape("WINJ26", "2026-03-16", 182_000),
    );

    let first = day_before_path(&monday).expect("one of the two");
    for _ in 0..5 {
        assert_eq!(
            day_before_path(&monday).as_ref(),
            Some(&first),
            "the same file every time, whatever order the folder lists in"
        );
    }
}

/// Quotes are parallel to trades or they are nothing. Documented at the
/// join, and pinned here so it stays a decision rather than an accident.
#[test]
fn a_joined_day_without_quotes_leaves_the_session_without_them() {
    let scratch = ScratchDir::new("day-before-quotes");
    scratch.write(
        "WINJ26/20260313.csv",
        &named_tape("WINJ26", "2026-03-13", 181_000),
    );
    let monday = scratch.write("WINJ26/20260316.csv", QUOTED);

    let options = ParseOptions { keep_quotes: true };
    let alone = Session::load(&monday, options).unwrap();
    assert_eq!(alone.quotes.len(), alone.trades.len(), "the day has quotes");

    let joined = Session::load_with_day_before(&monday, options).unwrap();
    assert_eq!(joined.day_before_prints(), 2, "the day before joined");
    assert!(
        joined.quotes.is_empty(),
        "a half-aligned column would put yesterday's bid beside today's print"
    );
}

#[test]
fn a_tape_further_back_than_a_long_weekend_is_not_the_day_before() {
    let scratch = ScratchDir::new("day-before-gap");
    scratch.write("WINJ26/20251201.csv", &tape("2025-12-01", 170_000));
    let day = scratch.write("WINJ26/20260316.csv", &tape("2026-03-16", 182_000));

    assert!(
        day_before_path(&day).is_none(),
        "an old recording is not the session before this one"
    );
}

#[test]
fn joining_puts_yesterdays_prints_in_front_and_says_how_many() {
    let scratch = ScratchDir::new("day-before-join");
    scratch.write("WINJ26/20260313.csv", &tape("2026-03-13", 181_000));
    let monday = scratch.write("WINJ26/20260316.csv", &tape("2026-03-16", 182_000));

    let session = Session::load_with_day_before(&monday, ParseOptions::default()).unwrap();
    let joined = session.day_before.as_ref().expect("Friday was joined");
    assert_eq!(joined.prints, 2);
    assert_eq!(joined.date.unwrap().label(), "2026-03-13");
    assert_eq!(session.trades.len(), 4);
    assert_eq!(session.day_before_prints(), 2);
    // The session is still about Monday: its path, its day, its own open.
    assert_eq!(session.date.unwrap().label(), "2026-03-16");
    assert_eq!(session.path, monday);
    assert_eq!(
        session.trades[session.day_before_prints()].timestamp_ms,
        session.day_start_ms()
    );
    // The stream runs strictly forward, numbered once through, so nothing
    // keyed by print id ever sees the same one twice.
    assert!(
        session
            .trades
            .windows(2)
            .all(|w| w[0].timestamp_ms <= w[1].timestamp_ms),
        "the joined stream moves forward"
    );
    let ids: Vec<u64> = session.trades.iter().map(|t| t.agg_id).collect();
    assert_eq!(ids, vec![1, 2, 3, 4]);
}

#[test]
fn a_session_with_nothing_to_join_is_the_session_it_always_was() {
    let scratch = ScratchDir::new("day-before-alone");
    let tape = scratch.write("WINJ26/20260316.csv", SAMPLE);

    let joined = Session::load_with_day_before(&tape, ParseOptions::default()).unwrap();
    let plain = Session::load(&tape, ParseOptions::default()).unwrap();
    assert!(joined.day_before.is_none());
    assert!(joined.day_before_problem.is_none());
    assert_eq!(joined.day_before_prints(), 0);
    assert_eq!(joined.trades, plain.trades);
    assert_eq!(joined.day_start_ms(), plain.start_ms());
}

#[test]
fn a_broken_day_before_never_costs_the_trader_the_session() {
    let scratch = ScratchDir::new("day-before-broken");
    scratch.write("WINJ26/20260313.csv", "Date,Time,Price\n");
    let monday = scratch.write("WINJ26/20260316.csv", &tape("2026-03-16", 182_000));

    let session = Session::load_with_day_before(&monday, ParseOptions::default())
        .expect("Monday still plays");
    assert_eq!(session.trades.len(), 2, "Monday, whole");
    assert!(session.day_before.is_none());
    let problem = session
        .day_before_problem
        .as_ref()
        .expect("and the interface can say why yesterday is missing");
    assert!(problem.detail.contains("20260313.csv"), "{problem:?}");
    assert!(!problem.advice.is_empty());
}

#[test]
fn the_run_up_beside_the_chosen_day_is_still_the_one_that_is_read() {
    let scratch = ScratchDir::new("day-before-context");
    scratch.write("WINJ26/20260313.csv", &tape("2026-03-13", 181_000));
    let monday = scratch.write("WINJ26/20260316.csv", &tape("2026-03-16", 182_000));
    scratch.write("WINJ26/20260316.context.csv", CONTEXT);

    let session = Session::load_with_day_before(&monday, ParseOptions::default()).unwrap();
    assert!(session.context.is_some(), "Monday's run-up, not Friday's");
    // The whole stream now opens on Friday, which is where the candles in
    // front of it have to stop.
    assert_eq!(session.start_ms(), session.trades[0].timestamp_ms);
    assert!(session.start_ms() < session.day_start_ms());
}

/// A tape of `date` from `open` to `close`.
fn spanning_tape(date: &str, open: &str, close: &str) -> String {
    format!(
        "# quantick-replay 1\n# symbol=WINJ26\n# timezone=-03:00\nDate,Time,Price,Volume,Side\n\
         {date},{open},100,1,B\n{date},{close},101,2,S\n"
    )
}

#[test]
fn an_all_day_tape_joins_only_when_no_weekday_is_missing_before_it() {
    const ALL_DAY: (&str, &str) = ("00:00:00.000", "23:59:59.000");
    const SESSION: (&str, &str) = ("09:00:00.000", "18:00:00.000");
    // 2026-03-06 is a Friday.
    for (case, (open, close), earlier, day, joins) in [
        ("all day, next day", ALL_DAY, "09", "10", true),
        ("all day, over a weekend", ALL_DAY, "06", "09", true),
        ("all day, Monday missing", ALL_DAY, "06", "10", false),
        ("all day, days apart", ALL_DAY, "07", "13", false),
        ("session, over a holiday", SESSION, "06", "10", true),
        (
            "23 hours exactly",
            ("00:00:00.000", "23:00:00.000"),
            "06",
            "10",
            true,
        ),
    ] {
        let scratch = ScratchDir::new("day-before-all-day");
        let write = |day: &str| {
            let text = spanning_tape(&format!("2026-03-{day}"), open, close);
            scratch.write(format!("WINJ26/202603{day}.csv"), &text)
        };
        write(earlier);
        let session =
            Session::load_with_day_before(&write(day), ParseOptions::default()).expect(case);
        assert_eq!(session.day_before.is_some(), joins, "{case}");
        assert_eq!(session.day_before_problem.is_none(), joins, "{case}");
    }
}
