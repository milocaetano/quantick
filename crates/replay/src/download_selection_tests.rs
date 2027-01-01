use std::path::PathBuf;

use super::*;
use crate::{SessionDate, SessionEntry, UtcOffset};

/// Two weeks across a month end, with the weekend between them missing,
/// as a broker's day list reads.
fn offered() -> BTreeSet<String> {
    [
        "2026-07-29",
        "2026-07-30",
        "2026-07-31",
        "2026-08-03",
        "2026-08-04",
        "2026-08-05",
    ]
    .iter()
    .map(|d| (*d).to_string())
    .collect()
}

fn picked(selection: &DaySelection) -> Vec<&str> {
    selection.iter().collect()
}

fn set(days: &[&str]) -> BTreeSet<String> {
    days.iter().map(|d| (*d).to_string()).collect()
}

fn selection_of(days: &[&str]) -> DaySelection {
    let mut selection = DaySelection::default();
    for day in days {
        selection.click(day, &offered(), false);
    }
    selection
}

#[test]
fn a_click_toggles_an_offered_day() {
    let mut selection = DaySelection::default();
    selection.click("2026-07-30", &offered(), false);
    assert_eq!(picked(&selection), ["2026-07-30"]);
    selection.click("2026-08-04", &offered(), false);
    assert_eq!(picked(&selection), ["2026-07-30", "2026-08-04"]);
    selection.click("2026-07-30", &offered(), false);
    assert_eq!(
        picked(&selection),
        ["2026-08-04"],
        "a second click takes it out"
    );
}

#[test]
fn a_day_the_provider_does_not_hold_is_never_picked() {
    let mut selection = DaySelection::default();
    selection.click("2026-08-01", &offered(), false);
    assert!(selection.is_empty(), "a Saturday has no tape");
    selection.click("2026-07-30", &offered(), false);
    selection.click("2026-08-02", &offered(), true);
    assert_eq!(
        picked(&selection),
        ["2026-07-30"],
        "nor does a Shift+click on one reach for a range"
    );
}

#[test]
fn shift_click_adds_every_offered_day_between_across_months_and_gaps() {
    let mut selection = DaySelection::default();
    selection.click("2026-07-30", &offered(), false);
    selection.click("2026-08-04", &offered(), true);
    assert_eq!(
        picked(&selection),
        ["2026-07-30", "2026-07-31", "2026-08-03", "2026-08-04"],
        "inclusive, across the month end, and the weekend stays out"
    );
}

#[test]
fn shift_click_runs_backwards_too() {
    let mut selection = DaySelection::default();
    selection.click("2026-08-04", &offered(), false);
    selection.click("2026-07-31", &offered(), true);
    assert_eq!(
        picked(&selection),
        ["2026-07-31", "2026-08-03", "2026-08-04"]
    );
}

#[test]
fn shift_click_adds_to_what_was_already_picked() {
    let mut selection = selection_of(&["2026-07-29", "2026-08-05"]);
    // The last click was the 5th, so the range runs from there.
    selection.click("2026-08-03", &offered(), true);
    assert_eq!(
        picked(&selection),
        ["2026-07-29", "2026-08-03", "2026-08-04", "2026-08-05"]
    );
}

#[test]
fn shift_click_with_nothing_clicked_yet_is_a_plain_click() {
    let mut selection = DaySelection::default();
    selection.click("2026-08-03", &offered(), true);
    assert_eq!(picked(&selection), ["2026-08-03"]);
}

#[test]
fn clearing_forgets_the_anchor_too() {
    let mut selection = selection_of(&["2026-07-29"]);
    selection.clear();
    assert!(selection.is_empty());
    selection.click("2026-08-04", &offered(), true);
    assert_eq!(
        picked(&selection),
        ["2026-08-04"],
        "a range from a day of another look-up is no range"
    );
}

#[test]
fn only_answers_for_exactly_one_day() {
    assert_eq!(DaySelection::default().only(), None);
    assert_eq!(selection_of(&["2026-07-30"]).only(), Some("2026-07-30"));
    let two = selection_of(&["2026-07-30", "2026-07-31"]);
    assert_eq!(two.only(), None);
    assert_eq!(two.len(), 2);
    assert!(two.contains("2026-07-31"));
}

/// A scanned folder holding these `(symbol, day)` tapes.
fn library_of(tapes: &[(&str, &str)]) -> Library {
    let entry = |(symbol, day): &(&str, &str)| SessionEntry {
        path: PathBuf::from(format!("replay/{symbol}/{day}.csv")),
        symbol: (*symbol).to_string(),
        date: SessionDate::parse(day),
        size_bytes: 0,
        timezone: UtcOffset::UTC,
        timezone_declared: true,
        side_source: None,
        has_quotes: false,
        notes: Vec::new(),
        provider: None,
        has_context: true,
        holed: false,
    };
    Library {
        root: PathBuf::from("replay"),
        sessions: tapes.iter().map(entry).collect(),
        problems: Vec::new(),
    }
}

/// A folder holding these tapes with no run-up file beside any of them.
fn tapes_only(tapes: &[(&str, &str)]) -> Library {
    let mut library = library_of(tapes);
    for entry in &mut library.sessions {
        entry.has_context = false;
    }
    library
}

/// A queue for `selection` with `held` already on disk.
fn plan(selection: &DaySelection, held: &[&str]) -> DayBatch {
    let held = set(held);
    DayBatch::plan(
        selection,
        |d| held.contains(d).then_some(true),
        DayTemplate::default(),
    )
}

/// The tab's days for WINV26, with `selection` picked over `library`.
fn days_over(selection: DaySelection, library: &Library) -> DownloadDays {
    let mut days = DownloadDays {
        selection,
        ..DownloadDays::default()
    };
    days.held.refresh(Some(library), "", "WINV26");
    days
}

fn template(symbol: &str) -> DayTemplate {
    DayTemplate {
        symbol: symbol.to_string(),
        context_sessions: 5,
        answers: vec![("utc-offset-s".into(), "-10800".into())],
        out_dir: PathBuf::from("replay"),
    }
}

#[test]
fn held_days_are_this_symbol_s_days_in_the_folder() {
    let library = library_of(&[("WINV26", "2026-08-03"), ("WINQ26", "2026-08-04")]);
    assert_eq!(
        held_days(&library, "", "WINV26"),
        set(&["2026-08-03"]),
        "another contract's tape is not this one's"
    );
}

#[test]
fn the_queue_runs_oldest_first_and_skips_held_days() {
    // Clicked newest first: the queue still starts at the oldest.
    let selection = selection_of(&["2026-08-05", "2026-08-03", "2026-07-30"]);
    let mut batch = plan(&selection, &["2026-08-03"]);

    let rows: Vec<(&str, &DayStatus)> = batch
        .rows()
        .iter()
        .map(|r| (r.day.as_str(), &r.status))
        .collect();
    assert_eq!(
        rows,
        [
            ("2026-07-30", &DayStatus::Waiting),
            ("2026-08-03", &DayStatus::AlreadyHere { run_up: true }),
            ("2026-08-05", &DayStatus::Waiting),
        ]
    );
    assert_eq!(batch.to_fetch(), 2);

    assert_eq!(batch.begin_next().as_deref(), Some("2026-07-30"));
    assert_eq!(batch.begin_next(), None, "one day at a time");
    batch.progress(900);
    assert_eq!(batch.running(), Some("2026-07-30"));
    batch.finish();
    assert_eq!(
        batch.rows()[0].status,
        DayStatus::Fetched {
            ticks: 900,
            run_up: 0
        }
    );
    assert_eq!(
        batch.begin_next().as_deref(),
        Some("2026-08-05"),
        "the held day is never asked for"
    );
    batch.finish();
    assert_eq!(batch.begin_next(), None);
    assert!(batch.is_finished());
}

#[test]
fn a_refused_day_does_not_stop_the_rest() {
    let selection = selection_of(&["2026-07-29", "2026-07-30", "2026-07-31"]);
    let mut batch = plan(&selection, &["2026-07-31"]);
    assert_eq!(batch.begin_next().as_deref(), Some("2026-07-29"));
    batch.refuse(
        "the terminal holds no ticks for that day".to_string(),
        Some("Pick another day.".to_string()),
        false,
    );
    assert!(!batch.is_finished());
    assert_eq!(batch.begin_next().as_deref(), Some("2026-07-30"));
    batch.progress(10);
    batch.finish();
    assert!(batch.is_finished());

    let summary = batch.summary();
    assert_eq!(
        summary,
        BatchSummary {
            fetched: 1,
            short_run_up: 0,
            already_here: 1,
            without_run_up: 0,
            refused: 1,
            not_tried: 0,
            cancelled: 0,
            ticks: 10,
        }
    );
    let line = summary.line();
    assert!(line.contains("1 fetched"), "{line}");
    assert!(line.contains("1 already here"), "{line}");
    assert!(line.contains("1 refused"), "{line}");
    assert!(!line.contains("cancelled"), "nothing was: {line}");
    assert!(
        batch.rows()[0].line(0).contains("no ticks for that day"),
        "the refusal is said on its own row: {}",
        batch.rows()[0].line(0)
    );
}

#[test]
fn cancelling_stops_the_running_day_and_everything_behind_it() {
    let selection = selection_of(&["2026-07-29", "2026-07-30", "2026-07-31"]);
    let mut batch = plan(&selection, &[]);
    batch.begin_next();
    batch.finish();
    batch.begin_next();
    batch.cancel();
    assert!(batch.is_finished());
    assert_eq!(batch.running(), None);
    assert_eq!(batch.begin_next(), None, "nothing starts after a cancel");
    let summary = batch.summary();
    assert_eq!((summary.fetched, summary.cancelled), (1, 2));
    assert!(summary.line().contains("2 cancelled"), "{}", summary.line());
}

#[test]
fn the_estimate_counts_every_selected_day() {
    let selection = selection_of(&["2026-07-29", "2026-07-30", "2026-07-31"]);
    let days = days_over(selection.clone(), &library_of(&[("WINV26", "2026-07-30")]));
    let estimate = days.estimate();
    assert!(estimate.contains("2 of 3 days"), "{estimate}");
    assert!(estimate.contains("1 saved"), "{estimate}");
    assert!(estimate.contains("93.5 MB"), "two tapes' worth: {estimate}");

    let all = [
        ("WINV26", "2026-07-29"),
        ("WINV26", "2026-07-30"),
        ("WINV26", "2026-07-31"),
    ];
    let all_here = days_over(selection, &library_of(&all));
    assert!(
        all_here.estimate().contains("all saved"),
        "{}",
        all_here.estimate()
    );
}

#[test]
fn a_refusal_every_day_would_repeat_stops_the_rest_untried() {
    let selection = selection_of(&["2026-07-29", "2026-07-30", "2026-07-31"]);
    let mut batch = plan(&selection, &[]);
    batch.begin_next();
    batch.refuse(
        "quantick could not reach the MetaTrader 5 terminal".to_string(),
        Some("Open the terminal and log in.".to_string()),
        true,
    );
    assert!(batch.is_finished(), "nothing is left to ask for");
    assert_eq!(batch.begin_next(), None);
    let summary = batch.summary();
    assert_eq!((summary.refused, summary.not_tried), (1, 2));
    assert!(summary.line().contains("2 not tried"), "{}", summary.line());
    let refused = batch.rows()[0].line(0);
    assert!(
        refused.contains("Open the terminal and log in."),
        "the fix is kept beside the refusal: {refused}"
    );
    assert!(
        batch.rows()[1].line(0).contains("same refusal"),
        "and the untried days say why: {}",
        batch.rows()[1].line(0)
    );
}

#[test]
fn every_day_is_asked_with_the_template_frozen_at_the_click() {
    let mut days = days_over(
        selection_of(&["2026-07-29", "2026-07-30"]),
        &library_of(&[]),
    );
    days.begin(template("WINV26"));
    let (first, asked) = days.begin_next().expect("a first day");
    assert_eq!(
        (first.as_str(), &asked),
        ("2026-07-29", &template("WINV26"))
    );
    days.finish();
    // Whatever the picks say now, the rest of the queue is this request.
    days.selection.clear();
    let (second, asked) = days.begin_next().expect("a second day");
    assert_eq!((second.as_str(), asked), ("2026-07-30", template("WINV26")));
}

#[test]
fn the_held_days_are_read_once_per_scan_and_symbol() {
    let mut held = HeldDays::default();
    held.refresh(Some(&library_of(&[("WINV26", "2026-07-29")])), "", "WINV26");
    assert!(held.contains("2026-07-29"));
    // Same symbol, no rescan: the cache answers, not the library.
    held.refresh(Some(&library_of(&[])), "", "WINV26");
    assert!(held.contains("2026-07-29"), "not re-read every frame");
    held.rescanned();
    held.refresh(Some(&library_of(&[])), "", "WINV26");
    assert!(!held.contains("2026-07-29"), "a rescan is read afresh");
    held.refresh(Some(&library_of(&[("WINQ26", "2026-07-30")])), "", "WINQ26");
    assert!(held.contains("2026-07-30"), "so is another symbol");
}

/// A tape is already here with or without its run-up — a day before, a
/// broker that served none, a hand-corrected file — and is never fetched
/// over; one without says so. Each scan answers afresh.
#[test]
fn a_tape_is_held_with_or_without_its_run_up_and_says_which() {
    let mut held = HeldDays::default();
    held.refresh(Some(&tapes_only(&[("WINV26", "2026-07-29")])), "", "WINV26");
    assert!(held.contains("2026-07-29"), "a tape alone is held");
    assert!(!held.has_run_up("2026-07-29"));

    held.rescanned();
    held.refresh(Some(&library_of(&[("WINV26", "2026-07-29")])), "", "WINV26");
    assert!(held.contains("2026-07-29") && held.has_run_up("2026-07-29"));

    held.rescanned();
    held.refresh(Some(&tapes_only(&[("WINV26", "2026-07-29")])), "", "WINV26");
    assert!(
        held.contains("2026-07-29") && !held.has_run_up("2026-07-29"),
        "and each scan answers afresh"
    );

    let mut folder = tapes_only(&[("WINV26", "2026-07-29")]);
    folder
        .sessions
        .extend(library_of(&[("WINV26", "2026-07-30")]).sessions);
    let mut days = days_over(
        selection_of(&["2026-07-29", "2026-07-30", "2026-07-31"]),
        &folder,
    );
    days.begin(template("WINV26"));
    let batch = days.batch().expect("a batch");
    assert_eq!(batch.to_fetch(), 1, "neither tape is fetched over");
    let line = batch.rows()[0].line(5);
    assert!(line.contains("no run-up"), "{line}");
    assert!(!batch.rows()[1].line(5).contains("no run-up"));
    let summary = batch.summary().line();
    assert!(
        summary.contains("2 already here (1 without run-up)"),
        "{summary}"
    );
}

#[test]
fn un_picking_a_day_leaves_no_anchor_to_range_from() {
    let mut selection = selection_of(&["2026-07-29", "2026-08-04"]);
    selection.click("2026-08-04", &offered(), false);
    selection.click("2026-07-31", &offered(), true);
    assert_eq!(
        picked(&selection),
        ["2026-07-29", "2026-07-31"],
        "the day just taken out is not put back by a range"
    );
}

/// A run-up the broker served short is said on the row and counted, in
/// the single-day path's words.
#[test]
fn a_short_run_up_is_labelled_on_its_row_and_in_the_summary() {
    let mut days = days_over(
        selection_of(&["2026-07-29", "2026-07-30", "2026-07-31"]),
        &library_of(&[]),
    );
    days.begin(template("WINV26"));
    days.begin_next();
    days.progress(300);
    days.run_up(2);
    days.finish();
    days.begin_next();
    // No run-up written at all: the broker had none.
    days.finish();
    days.begin_next();
    days.run_up(5);
    days.finish();

    let batch = days.batch().expect("a batch");
    let line = batch.rows()[0].line(5);
    assert!(line.contains("run-up 2 of 5"), "{line}");
    assert!(
        batch.rows()[1].line(5).contains("0 of 5"),
        "{}",
        batch.rows()[1].line(5)
    );
    assert!(
        !batch.rows()[2].line(5).contains("short"),
        "{}",
        batch.rows()[2].line(5)
    );
    let summary = batch.summary();
    assert_eq!(summary.short_run_up, 2);
    assert!(
        summary.line().contains("2 with a short run-up"),
        "{}",
        summary.line()
    );
}

#[test]
fn nothing_is_left_to_fetch_when_every_pick_is_here() {
    let library = library_of(&[("WINV26", "2026-07-29"), ("WINV26", "2026-07-30")]);
    let all = days_over(selection_of(&["2026-07-29", "2026-07-30"]), &library);
    assert!(all.nothing_to_fetch());
    let one_more = days_over(selection_of(&["2026-07-29", "2026-07-31"]), &library);
    assert!(!one_more.nothing_to_fetch());
}

#[test]
fn the_day_before_is_the_broker_s_previous_day_and_only_for_one_pick() {
    let library = library_of(&[("WINV26", "2026-07-31")]);
    let monday = days_over(selection_of(&["2026-08-03"]), &library);
    assert_eq!(day_before(&offered(), "2026-08-03"), Some("2026-07-31"));
    assert_eq!(
        day_before(&offered(), "2026-07-29"),
        None,
        "the oldest held"
    );
    let target = monday.day_before_target(true, Some(&offered()));
    assert_eq!(
        target,
        Some(DayBeforeTarget {
            day: "2026-07-31".to_string(),
            on_disk: true
        })
    );
    assert_eq!(
        target.and_then(|t| t.to_fetch()),
        None,
        "held: joined, not fetched"
    );
    assert_eq!(monday.day_before_target(false, Some(&offered())), None);
    assert_eq!(monday.day_before_target(true, None), None, "no look-up yet");
    let two = days_over(selection_of(&["2026-08-03", "2026-08-04"]), &library);
    assert_eq!(two.day_before_target(true, Some(&offered())), None);
    assert!(
        two.day_before_note(true, true, None)
            .starts_with("Off with several")
    );
}

#[test]
fn counts_and_sizes_read_at_a_glance() {
    // The comma the Get data tab has always grouped prints with.
    assert_eq!(prints(389_622), "389,622");
    assert_eq!(prints(1_000_000), "1,000,000");
    assert_eq!(prints(7), "7");
    assert_eq!(size_label(49_000_000), "46.7 MB");
}

#[test]
fn a_day_is_parsed_out_of_the_provider_s_own_spelling() {
    assert_eq!(parse_day("2026-08-12"), Some((2026, 8, 12)));
    assert_eq!(parse_day("nonsense"), None);
}

#[test]
fn a_plain_press_picks_one_day_while_ctrl_and_shift_pick_more() {
    let mut selection = DaySelection::default();
    let rows: [(&str, bool, bool, &[&str]); 6] = [
        ("2026-07-29", false, false, &["2026-07-29"]),
        ("2026-07-31", false, false, &["2026-07-31"]),
        ("2026-07-31", false, false, &["2026-07-31"]),
        (
            "2026-08-04",
            false,
            true,
            &["2026-07-31", "2026-08-03", "2026-08-04"],
        ),
        ("2026-08-03", true, false, &["2026-07-31", "2026-08-04"]),
        ("2026-08-01", false, false, &["2026-07-31", "2026-08-04"]),
    ];
    for (day, ctrl, shift, expected) in rows {
        selection.press(day, &offered(), ctrl, shift);
        assert_eq!(
            picked(&selection),
            expected,
            "{day} ctrl {ctrl} shift {shift}"
        );
    }
}

#[test]
fn a_day_before_counts_only_where_the_download_writes() {
    // A copy with no provider folder is saved, yet no new day would join it.
    let library = library_of(&[("WINV26", "2026-07-29")]);
    let offered: BTreeSet<String> = ["2026-07-29", "2026-07-30"].map(String::from).into();
    let mut days = DownloadDays::default();
    days.held.refresh(Some(&library), "alpha", "WINV26");
    days.selection.press("2026-07-30", &offered, false, false);
    assert!(days.held.contains("2026-07-29"), "still listed as saved");
    let target = days
        .day_before_target(true, Some(&offered))
        .expect("a day before");
    assert!(!target.on_disk, "fetched into the provider's own folder");
}
