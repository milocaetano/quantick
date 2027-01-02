use std::sync::{Arc, Mutex};

use super::*;
use quantick_replay::download_selection::DayStatus;
use quantick_replay::format::UtcOffset;
use quantick_sources::plugin::{ReplayChoice, ReplayDay};

fn days(symbol: &str, held: &[&str]) -> ReplayAnswer {
    ReplayAnswer::Days {
        symbol: symbol.to_string(),
        days: (held.iter())
            .map(|day| ReplayDay {
                bytes: None,
                day: day.to_string(),
                detail: "trades".to_string(),
            })
            .collect(),
    }
}

fn refusal(headline: &str, fix: Option<&str>, every_day: bool) -> ReplayAnswer {
    ReplayAnswer::Failed {
        headline: headline.to_string(),
        fix: fix.map(str::to_string),
        every_day,
        ask: None,
    }
}

/// A source that cannot measure a clock and asks for it.
fn clock_refusal() -> ReplayAnswer {
    ReplayAnswer::Failed {
        headline: "no clock offset".to_string(),
        fix: Some("pass --utc-offset-s (B3 brokers use -10800)".to_string()),
        every_day: true,
        ask: Some(ReplayAsk {
            key: "utc-offset-s".to_string(),
            label: "Broker clock".to_string(),
            note: String::new(),
            choices: vec![ReplayChoice {
                value: "-10800".to_string(),
                label: "-03:00".to_string(),
            }],
        }),
    }
}

#[test]
fn an_unmeasurable_clock_raises_the_control_that_answers_it() {
    // The provider's own advice names a command-line flag. Someone
    // standing in a window cannot act on that, so the question is asked
    // where they are — and the advice is rewritten to point at it.
    let mut panel = GetDataPanel::new();
    assert!(
        panel.ask.is_none(),
        "nobody thinks about this until it fails"
    );

    panel.absorb(clock_refusal());

    assert!(panel.ask.is_some(), "the control comes up");
    assert_eq!(
        panel.answer.as_deref(),
        Some("-10800"),
        "the first choice is picked"
    );
    let Phase::Failed { fix, .. } = &panel.phase else {
        panic!("the failure is still shown");
    };
    let fix = fix.as_deref().unwrap_or_default();
    assert!(
        !fix.contains("--utc-offset-s"),
        "no command-line flags in a window: {fix}"
    );
    assert!(fix.contains("Pick the"), "it points at the control: {fix}");
}

#[test]
fn retyping_the_symbol_invalidates_the_calendar() {
    // Showing WINQ26's days under the name WINV26 is the fastest possible
    // way to download the wrong contract.
    let mut panel = GetDataPanel::new();
    panel.symbol = "WINQ26".to_string();
    panel.available_for = "WINQ26".to_string();
    panel.available = Some(BTreeSet::from(["2026-08-12".to_string()]));
    assert_eq!(panel.symbol.trim(), panel.available_for);

    panel.symbol = "WINV26".to_string();
    assert_ne!(
        panel.symbol.trim(),
        panel.available_for,
        "the calendar is stale and must be looked up again"
    );
}

#[test]
fn a_download_needs_a_day_that_was_offered() {
    let mut panel = GetDataPanel::new();
    panel.symbol = "WINQ26".to_string();
    assert!(
        panel.days.selection.is_empty(),
        "nothing is picked before a look-up"
    );
    // `download` is a no-op without a day, so a stray click cannot start
    // a request the calendar never authorised.
    panel.download("/replay");
    assert!(panel.job.is_none());
    assert!(matches!(panel.phase, Phase::Idle));
}

#[test]
fn a_probe_reply_moves_the_calendar_to_where_the_data_is() {
    // The panel owns no clock, so it opens on a placeholder month. The
    // first answer has to land the trader on the month that has data,
    // or every download starts with two clicks of month navigation.
    let mut panel = GetDataPanel::new();
    assert_eq!(panel.month, PLACEHOLDER_MONTH);
    panel.absorb(days("WINQ26", &["2026-07-31", "2026-08-12"]));
    assert_eq!(panel.month, CivilDate::from_ymd(2026, 8, 1));
}

/// Choosing a market runs nothing: a day on disk must play with no command.
/// A look-up's refusal belongs to the market it was about.
#[test]
fn choosing_a_market_runs_nothing_and_clears_the_last_refusal() {
    let mut panel = GetDataPanel::new();
    let offered = BTreeSet::from(["2026-07-21".to_owned()]);
    panel.choose("p", "WINQ26", None);
    panel.days.selection.click("2026-07-21", &offered, false);
    panel.absorb(refusal("the terminal does not serve WINQ26", None, false));

    panel.choose("p", "WINV26", None);

    assert_eq!(panel.symbol, "WINV26");
    assert!(panel.job.is_none(), "nothing was asked");
    assert!(panel.days.selection.is_empty());
    assert!(matches!(panel.phase, Phase::Idle));
}

#[test]
fn choosing_another_market_during_a_look_up_leaves_the_page_free() {
    let (mut panel, _) = panel_picking(&["2026-08-31"], false);
    panel.probe("replay");
    assert!(panel.is_busy(), "the first market is being asked");

    panel.choose("p", "WINV26", None);
    assert!(!panel.is_busy(), "no job is left to be busy with");

    panel.probe("replay");
    assert!(matches!(panel.phase, Phase::Probing) && panel.job.is_some());
}

/// A panel that has been told which days the broker holds, and which one
/// the trader picked. A week with a weekend in it, so the day before
/// Monday has to be Friday and not Sunday.
fn panel_on(day: &str) -> GetDataPanel {
    let mut panel = GetDataPanel::new();
    panel.absorb(days(
        "WINV26",
        &[
            "2026-08-25",
            "2026-08-26",
            "2026-08-27",
            "2026-08-28",
            "2026-08-31",
        ],
    ));
    panel.symbol = "WINV26".to_string();
    let offered = panel.available.clone().unwrap_or_default();
    panel.days.selection.click(day, &offered, false);
    after_a_frame(&mut panel);
    panel
}

/// Resolve the day before, as drawing the tab does once per frame.
///
/// The panel reads the target rather than deriving it on demand, because
/// the moment it is needed — folding a finished download — has neither the
/// library nor the folder in hand. Tests that change what the answer
/// depends on have to stand a frame in for the same reason.
fn after_a_frame(panel: &mut GetDataPanel) {
    panel.day_before_target = panel.resolve_day_before();
}

/// The broker's day before `day`, as the panel's calendar has it.
fn day_before_of<'a>(panel: &'a GetDataPanel, day: &str) -> Option<&'a str> {
    let offered = panel.available.as_ref().expect("the look-up answered");
    quantick_replay::download_selection::day_before(offered, day)
}

/// A frame over a folder freshly scanned to hold these days of WINV26.
fn holding(panel: &mut GetDataPanel, days: &[&str]) {
    panel.folder_rescanned();
    let day_before = panel.day_before;
    panel.pump(Some(&library_holding(days)), day_before);
}

/// A scanned replay folder holding these days of WINV26 and nothing else.
fn library_holding(days: &[&str]) -> Library {
    Library {
        root: PathBuf::from("replay"),
        problems: Vec::new(),
        sessions: days
            .iter()
            .map(|day| quantick_replay::SessionEntry {
                path: PathBuf::from(format!("replay/WINV26/{day}.csv")),
                symbol: "WINV26".to_string(),
                date: quantick_replay::SessionDate::parse(day),
                size_bytes: 0,
                timezone: UtcOffset::UTC,
                timezone_declared: true,
                side_source: None,
                has_quotes: false,
                notes: Vec::new(),
                provider: None,
                has_context: true,
                holed: false,
            })
            .collect(),
    }
}

/// [`library_holding`], with no run-up file beside any tape.
fn tapes_only(days: &[&str]) -> Library {
    let mut library = library_holding(days);
    for entry in &mut library.sessions {
        entry.has_context = false;
    }
    library
}

#[test]
fn the_day_before_is_the_one_the_broker_holds_not_the_one_the_calendar_has() {
    // Monday: the day before it at this broker is the Friday.
    let monday = panel_on("2026-08-31");
    assert_eq!(day_before_of(&monday, "2026-08-31"), Some("2026-08-28"));
    assert_eq!(
        monday.day_before_to_fetch().as_deref(),
        Some("2026-08-28"),
        "and that is the day a download would ask for"
    );

    // The oldest day it holds has nothing before it, which is not a
    // failure — it is the honest end of the record.
    let oldest = panel_on("2026-08-25");
    assert_eq!(day_before_of(&oldest, "2026-08-25"), None);
    assert_eq!(oldest.day_before_to_fetch(), None);
}

#[test]
fn with_the_tick_off_nothing_is_fetched_behind_the_chosen_day() {
    let mut panel = panel_on("2026-08-31");
    panel.day_before = false;
    after_a_frame(&mut panel);
    assert_eq!(
        day_before_of(&panel, "2026-08-31"),
        Some("2026-08-28"),
        "the broker still holds it"
    );
    assert_eq!(
        panel.day_before_to_fetch(),
        None,
        "the trader simply did not ask for it"
    );
}

#[test]
fn a_finished_download_holds_the_tape_back_until_the_day_before_is_in() {
    let mut panel = panel_on("2026-08-31");
    panel.phase = Phase::Running { ticks: 1_200 };
    let tape = PathBuf::from("replay/WINV26/20260831.csv");

    let action = panel.absorb(ReplayAnswer::Done { tape: tape.clone() });

    assert!(
        action.is_none(),
        "the browser is told once, when both days are on disk"
    );
    assert_eq!(panel.pending_tape.as_ref(), Some(&tape));
    assert_eq!(
        panel.chain_day.as_deref(),
        Some("2026-08-28"),
        "and the day before is queued behind it"
    );
    assert!(
        matches!(panel.phase, Phase::Finished { ticks: 1_200, .. }),
        "the day the trader asked for is finished either way"
    );
}

#[test]
fn with_nothing_to_fetch_behind_it_a_download_lands_at_once() {
    let mut panel = panel_on("2026-08-25");
    panel.phase = Phase::Running { ticks: 7 };
    let tape = PathBuf::from("replay/WINV26/20260825.csv");

    let action = panel.absorb(ReplayAnswer::Done { tape: tape.clone() });

    assert!(matches!(action, Some(GetDataAction::Downloaded(p)) if p == tape));
    assert!(panel.chain_day.is_none());
    assert!(panel.pending_tape.is_none());
}

/// The report this half exists to prevent: a trader who asked for two days
/// and lost the one they actually picked because the extra one failed.
#[test]
fn a_refused_day_before_still_hands_over_the_day_that_was_asked_for() {
    let mut panel = panel_on("2026-08-31");
    let tape = PathBuf::from("replay/WINV26/20260831.csv");
    panel.pending_tape = Some(tape.clone());
    panel.day_before_stage = Some(DayBeforeStage::Running {
        day: "2026-08-28".to_string(),
        ticks: 0,
    });

    let action = panel.absorb(refusal(
        "the terminal holds no ticks for that day",
        None,
        false,
    ));

    assert!(matches!(action, Some(GetDataAction::Downloaded(p)) if p == tape));
    assert!(
        matches!(panel.day_before_stage, Some(DayBeforeStage::Failed { .. })),
        "and the interface can say the day before did not come"
    );
    assert!(
        !matches!(panel.phase, Phase::Failed { .. }),
        "the chosen day's download did not fail"
    );
}

/// The chosen day's phase stays finished while its optional predecessor is
/// fetched. Progress from that second worker must not make `poll` mistake
/// the finished first phase for the end of the still-running second job.
#[test]
fn day_before_progress_keeps_its_job_connected() {
    let mut panel = panel_on("2026-08-31");
    panel.phase = Phase::Finished {
        ticks: 1_200,
        sessions: 5,
        complete: true,
    };
    panel.day_before_stage = Some(DayBeforeStage::Running {
        day: "2026-08-28".to_string(),
        ticks: 0,
    });
    let (sender, events) = std::sync::mpsc::channel();
    sender
        .send(ReplayAnswer::Progress {
            trades: 250_000,
            bytes: None,
            total_bytes: None,
        })
        .expect("the live worker still owns its receiver");
    panel.job = Some(DownloadJob::stopped_for_test(events));

    let action = panel.poll();

    assert!(action.is_none());
    assert!(panel.job.is_some(), "the second worker is still running");
    assert!(matches!(
        panel.day_before_stage,
        Some(DayBeforeStage::Running { ticks: 250_000, .. })
    ));
    drop(sender);
}

/// The caption under the tick and the tick itself are one statement. They
/// disagreed once — the caption keyed off whether a day had been picked,
/// so a ticked box sat over "only the day you pick is downloaded" — and a
/// trader reading that has been told the feature is off while it is on.
#[test]
fn the_note_under_the_tick_never_contradicts_it() {
    let mut panel = panel_on("2026-08-31");
    assert!(
        panel.day_before_note().contains("2026-08-28"),
        "{}",
        panel.day_before_note()
    );

    // No day picked yet: still coming, it just cannot be named yet.
    panel.days.selection.clear();
    after_a_frame(&mut panel);
    assert!(
        panel.day_before_note().contains("comes with the day"),
        "{}",
        panel.day_before_note()
    );

    panel.day_before = false;
    after_a_frame(&mut panel);
    assert!(
        panel.day_before_note().starts_with("Only the picked day"),
        "{}",
        panel.day_before_note()
    );

    // The oldest day the broker holds has nothing behind it, and says so
    // rather than promising a day that will never arrive.
    let oldest = panel_on("2026-08-25");
    assert!(
        oldest.day_before_note().contains("no earlier day"),
        "{}",
        oldest.day_before_note()
    );
}

/// Cancelling the second half, or losing it to a killed terminal, must
/// still hand over the day the trader asked for. It is already on disk;
/// a browser that is never told never rescans, and a downloaded day that
/// does not appear in the list is a download that did nothing.
#[test]
fn a_second_half_that_stops_without_a_word_still_hands_the_day_over() {
    let mut panel = panel_on("2026-08-31");
    let tape = PathBuf::from("replay/WINV26/20260831.csv");
    panel.pending_tape = Some(tape.clone());
    panel.day_before_stage = Some(DayBeforeStage::Running {
        day: "2026-08-28".to_string(),
        ticks: 400,
    });
    // A job whose sender is already gone: what cancel, a killed terminal
    // and a crashed exporter all look like from here.
    let (_, events) = std::sync::mpsc::channel::<ReplayAnswer>();
    panel.job = Some(DownloadJob::stopped_for_test(events));

    let action = panel.poll();

    assert!(matches!(action, Some(GetDataAction::Downloaded(p)) if p == tape));
    assert!(
        matches!(panel.day_before_stage, Some(DayBeforeStage::Failed { .. })),
        "and the row says the day before did not come"
    );
    assert!(panel.pending_tape.is_none(), "handed over exactly once");
    assert!(
        !matches!(panel.phase, Phase::Failed { .. }),
        "the chosen day's download did not fail"
    );
}

/// A tape the trader already has is not downloaded again. Re-exporting a
/// day costs them tens of megabytes and minutes, and overwrites a
/// recording they may have imported or corrected by hand — while the day
/// still joins the chart, which is the whole point of the setting on a
/// folder that has been filling up for weeks.
#[test]
fn a_day_before_already_in_the_folder_is_joined_but_never_re_downloaded() {
    let mut panel = panel_on("2026-08-31");
    holding(&mut panel, &["2026-08-28"]);

    assert!(
        panel.day_before_target.as_ref().is_some_and(|t| t.on_disk),
        "the folder holds it"
    );
    assert_eq!(
        panel.day_before_to_fetch(),
        None,
        "so nothing is downloaded for it"
    );
    assert!(
        panel.day_before_note().contains("is saved"),
        "{}",
        panel.day_before_note()
    );

    // And a folder that does not hold it downloads it as before.
    holding(&mut panel, &[]);
    assert_eq!(panel.day_before_to_fetch().as_deref(), Some("2026-08-28"));
}

/// Before the terminal has answered, "the broker holds no earlier day" is
/// a claim about a record this panel has not been shown.
#[test]
fn a_look_up_still_running_never_reports_what_the_broker_holds() {
    let mut panel = panel_on("2026-08-31");
    panel.available = None;
    after_a_frame(&mut panel);

    let note = panel.day_before_note();
    assert!(note.contains("once the source lists"), "{note}");
    assert!(
        !note.contains("no earlier day"),
        "a fact it has not been told: {note}"
    );
}

#[test]
fn a_new_request_forgets_the_last_one_s_day_before() {
    let mut panel = panel_on("2026-08-31");
    panel.pending_tape = Some(PathBuf::from("replay/WINV26/20260831.csv"));
    panel.day_before_stage = Some(DayBeforeStage::Done {
        day: "2026-08-28".to_string(),
        ticks: 9,
    });

    panel.probe("replay");

    assert!(panel.day_before_stage.is_none());
    assert!(panel.pending_tape.is_none());
    assert!(panel.chain_day.is_none());
}

/// A source that remembers every request and launches nothing that
/// answers: the test hands each job its events itself. With `refuse`, it
/// cannot launch at all, as a machine with no Python cannot.
struct RecordingSource {
    asked: Arc<Mutex<Vec<DownloadRequest>>>,
    refuse: bool,
}

impl SessionSource for RecordingSource {
    fn label(&self) -> String {
        "Recording".to_string()
    }

    fn commands(
        &self,
        request: &DownloadRequest,
    ) -> Result<Vec<std::process::Command>, DownloadError> {
        self.asked
            .lock()
            .expect("one test thread")
            .push(request.clone());
        if self.refuse {
            return Err(DownloadError::NoInterpreter {
                tried: "none".to_string(),
            });
        }
        Ok(Vec::new())
    }
}

type Asked = Arc<Mutex<Vec<DownloadRequest>>>;

/// [`panel_on`] with every one of `days` picked, served by a source that
/// records what it was asked for.
fn panel_picking(days: &[&str], refuse: bool) -> (GetDataPanel, Asked) {
    let mut panel = panel_on(days[0]);
    let offered = panel.available.clone().unwrap_or_default();
    for day in &days[1..] {
        panel.days.selection.click(day, &offered, false);
    }
    let asked = Asked::default();
    let log = Arc::clone(&asked);
    panel.lookup = Box::new(move |_| {
        Ok(Box::new(RecordingSource {
            asked: Arc::clone(&log),
            refuse,
        }))
    });
    (panel, asked)
}

/// The days asked for so far, in order.
fn asked(log: &Asked) -> Vec<String> {
    let requests = log.lock().expect("one test thread");
    requests.iter().filter_map(|r| r.day.clone()).collect()
}

/// The running job says `events` and ends; then a frame passes with the
/// tab never drawn.
fn land(panel: &mut GetDataPanel, events: Vec<ReplayAnswer>) -> Option<GetDataAction> {
    let (sender, receiver) = std::sync::mpsc::channel();
    for event in events {
        sender.send(event).expect("the receiver is held below");
    }
    drop(sender);
    panel.job = Some(DownloadJob::stopped_for_test(receiver));
    panel.pump(None, true)
}

fn done(day: &str) -> ReplayAnswer {
    ReplayAnswer::Done {
        tape: PathBuf::from(format!("replay/WINV26/{day}.csv")),
    }
}

fn statuses(panel: &GetDataPanel) -> Vec<DayStatus> {
    let rows = panel.days.batch().map(|b| b.rows().to_vec());
    rows.unwrap_or_default()
        .into_iter()
        .map(|r| r.status)
        .collect()
}

/// The whole queue, driven by frames that never draw the tab: a day is
/// refused, the next still comes, the held one is never asked for, and
/// nothing is ever handed over to open.
#[test]
fn several_days_move_on_frame_by_frame_with_the_tab_never_drawn() {
    let (mut panel, log) = panel_picking(
        &["2026-08-31", "2026-08-26", "2026-08-25", "2026-08-27"],
        false,
    );
    panel.folder_rescanned();
    panel.pump(Some(&library_holding(&["2026-08-26"])), true);

    panel.download("replay");
    assert_eq!(
        asked(&log),
        ["2026-08-25"],
        "the oldest first, one at a time"
    );

    let refused = land(
        &mut panel,
        vec![refusal(
            "WINV26 has no trades on 2026-08-25",
            Some("Pick another day."),
            false,
        )],
    );
    assert!(refused.is_none());
    assert_eq!(
        asked(&log),
        ["2026-08-25", "2026-08-27"],
        "a refusal does not stop it"
    );

    let landed = land(
        &mut panel,
        vec![
            ReplayAnswer::Progress {
                trades: 10,
                bytes: None,
                total_bytes: None,
            },
            done("20260827"),
        ],
    );
    assert!(
        matches!(landed, Some(GetDataAction::Fetched)),
        "a rescan, never a tape to select and open"
    );
    assert_eq!(asked(&log), ["2026-08-25", "2026-08-27", "2026-08-31"]);
    assert!(matches!(
        land(&mut panel, vec![done("20260831")]),
        Some(GetDataAction::Fetched)
    ));

    assert_eq!(
        statuses(&panel),
        [
            DayStatus::Refused {
                headline: "WINV26 has no trades on 2026-08-25".to_string(),
                fix: Some("Pick another day.".to_string()),
            },
            DayStatus::AlreadyHere { run_up: true },
            DayStatus::Fetched {
                ticks: 10,
                run_up: 0
            },
            DayStatus::Fetched {
                ticks: 0,
                run_up: 0
            },
        ],
        "the fix stays beside its refusal"
    );
    assert!(!panel.is_busy());
    assert!(panel.pending_tape.is_none() && panel.chain_day.is_none());
    assert!(
        matches!(panel.phase, Phase::Idle),
        "no single-day result stands in"
    );
}

/// One day lands too with the window closed, and is handed over to open.
#[test]
fn a_single_day_lands_with_the_tab_never_drawn() {
    let (mut panel, log) = panel_picking(&["2026-08-25"], false);
    panel.download("replay");
    assert_eq!(asked(&log), ["2026-08-25"]);
    let landed = land(&mut panel, vec![done("20260825")]);
    assert!(matches!(landed, Some(GetDataAction::Downloaded(_))));
    assert!(!panel.is_busy());
}

#[test]
fn a_refusal_every_day_would_repeat_stops_the_rest_untried() {
    let (mut panel, log) = panel_picking(&["2026-08-27", "2026-08-28", "2026-08-31"], false);
    panel.download("replay");
    land(
        &mut panel,
        vec![refusal(
            "quantick could not reach the MetaTrader 5 terminal",
            Some("Open the terminal and log in."),
            true,
        )],
    );
    assert_eq!(
        asked(&log),
        ["2026-08-27"],
        "nothing more is asked of a closed terminal"
    );
    assert_eq!(
        statuses(&panel)[1..],
        [DayStatus::NotTried, DayStatus::NotTried]
    );
    assert!(!panel.is_busy());
}

#[test]
fn a_source_that_cannot_launch_stops_the_batch_with_its_advice() {
    let (mut panel, log) = panel_picking(&["2026-08-27", "2026-08-28"], true);
    panel.download("replay");
    assert_eq!(asked(&log), ["2026-08-27"]);
    let advice = DownloadError::NoInterpreter {
        tried: "none".to_string(),
    }
    .advice();
    assert!(
        matches!(&statuses(&panel)[0], DayStatus::Refused { fix: Some(fix), .. } if *fix == advice),
        "{:?}",
        statuses(&panel)
    );
    assert_eq!(statuses(&panel)[1], DayStatus::NotTried);
}

#[test]
fn a_day_of_several_that_stops_without_a_word_does_not_stop_the_rest() {
    let (mut panel, log) = panel_picking(&["2026-08-27", "2026-08-28"], false);
    panel.download("replay");

    assert!(land(&mut panel, Vec::new()).is_none());

    assert!(
        matches!(&statuses(&panel)[0], DayStatus::Refused { headline, .. } if headline.contains("stopped")),
        "{:?}",
        statuses(&panel)
    );
    assert_eq!(asked(&log), ["2026-08-27", "2026-08-28"]);
}

/// Every later day is asked with the fields as they stood at the click,
/// whatever the trader edits while the queue runs.
#[test]
fn retyping_the_symbol_mid_queue_never_reaches_a_later_day() {
    let (mut panel, log) = panel_picking(&["2026-08-27", "2026-08-28"], false);
    panel.download("replay");
    panel.symbol = "WINQ26".to_string();
    panel.context_sessions = 20;
    panel.answer = Some("0".to_string());

    land(&mut panel, vec![done("20260827")]);

    let requests = log.lock().expect("one test thread").clone();
    assert_eq!(requests.len(), 2);
    let frozen = requests[0].template();
    assert_eq!(
        requests[1],
        DownloadRequest::for_day(&frozen, "2026-08-28".to_string())
    );
    assert_eq!(requests[1].symbol, "WINV26");
}

/// A cancel is only a request: the exporter may still be writing. Until
/// its worker has ended, the tab is busy and no new job replaces it.
#[test]
fn a_cancelled_queue_stays_busy_until_its_worker_has_ended() {
    let (mut panel, log) = panel_picking(&["2026-08-27", "2026-08-28"], false);
    panel.download("replay");
    panel.cancel();
    assert!(panel.is_busy(), "the cancelled worker has not ended yet");
    assert_eq!(statuses(&panel)[1], DayStatus::Cancelled);

    panel.download("replay");
    assert!(panel.job.is_some(), "the live job is never dropped");
    assert_eq!(asked(&log), ["2026-08-27"], "and nothing starts beside it");

    land(&mut panel, Vec::new());
    assert_eq!(asked(&log), ["2026-08-27"], "a refused click is not queued");
    panel.download("replay");
    assert_eq!(
        asked(&log),
        ["2026-08-27", "2026-08-27"],
        "the queue asked for again starts once the worker is gone"
    );
}

/// A probe and a Download are refused while the terminal works, so neither can
/// strand a queue. Another market may be looked at: the queue keeps its own.
#[test]
fn another_market_is_looked_at_while_a_queue_keeps_its_own() {
    let (mut panel, log) = panel_picking(&["2026-08-27", "2026-08-28"], false);
    panel.download("replay");

    panel.probe("replay");
    panel.download("replay");
    panel.choose("p", "WINQ26", None);

    assert_eq!(
        asked(&log),
        ["2026-08-27"],
        "nothing else reached the source"
    );
    assert!(panel.is_busy(), "the queue runs on");
    assert_eq!(panel.other_market(), Some("WINV26"));
    assert!(
        panel.resolve_day_before().is_none(),
        "another market's list"
    );

    land(&mut panel, vec![done("2026-08-27")]);
    assert_eq!(asked(&log), ["2026-08-27", "2026-08-28"]);
    assert_eq!(log.lock().unwrap()[1].symbol, "WINV26");
}

#[test]
fn download_is_refused_while_blocked() {
    let (mut panel, log) = panel_picking(&["2026-08-27"], false);
    panel.symbol.clear();
    panel.download("replay");
    assert!(asked(&log).is_empty(), "no symbol, no request");
    assert!(panel.job.is_none());
}

/// The first thing missing is the reason given, in the order a trader
/// fills the tab in.
#[test]
fn the_download_block_names_the_first_thing_missing() {
    type Row = (&'static str, fn(&mut GetDataPanel), Option<&'static str>);
    let rows: [Row; 7] = [
        ("ready", |_| {}, None),
        (
            "no symbol",
            |p| p.symbol.clear(),
            Some("Type a symbol first"),
        ),
        (
            "no symbol beats no pick",
            |p| {
                p.symbol.clear();
                p.days.selection.clear();
            },
            Some("Type a symbol first"),
        ),
        (
            "every pick held",
            |p| {
                let offered = p.available.clone().unwrap_or_default();
                p.days.selection.click("2026-08-28", &offered, false);
                holding(p, &["2026-08-27", "2026-08-28"]);
            },
            Some("Every picked day is already here"),
        ),
        (
            "not looked up",
            |p| {
                p.available = None;
                p.days.selection.clear();
            },
            Some("Look up the symbol's days first"),
        ),
        (
            "nothing picked",
            |p| p.days.selection.clear(),
            Some("Pick days from the calendar"),
        ),
        (
            "busy",
            |p| p.phase = Phase::Probing,
            Some("Waiting for the source"),
        ),
    ];
    for (row, arrange, expected) in rows {
        let mut panel = panel_on("2026-08-27");
        arrange(&mut panel);
        assert_eq!(panel.download_block(), expected, "row {row}");
    }
}

#[test]
fn the_estimate_names_the_day_before_only_when_it_comes_too() {
    let mut panel = panel_on("2026-08-31");
    panel.set_day_before(true);
    assert_eq!(
        panel.estimate_line().as_deref(),
        Some(
            format!(
                "2026-08-31 + 2026-08-28 · about {}",
                quantick_replay::download_selection::size_label(
                    quantick_replay::download_selection::tape_bytes(2)
                )
            )
            .as_str()
        ),
        "two tapes are sized as two"
    );

    panel.set_day_before(false);
    assert_eq!(
        panel.take_day_before_change(),
        Some(false),
        "the browser hears it"
    );
    assert_eq!(
        panel.estimate_line().as_deref(),
        Some(
            format!(
                "2026-08-31 · about {}",
                quantick_replay::download_selection::size_label(
                    quantick_replay::download_selection::tape_bytes(1)
                )
            )
            .as_str()
        ),
        "the caption answers for the tick just clicked"
    );

    panel.days.selection.clear();
    assert_eq!(
        panel.estimate_line(),
        None,
        "nothing picked, nothing to size"
    );
}

/// Poll until the load in flight has ended, within a bound.
fn settled(loader: &mut SessionLoader) -> Result<(), LoadError> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Some(result) = loader.poll() {
            return result;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the loader never answered"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn a_session_that_cannot_be_read_ends_the_load_with_its_advice() {
    let mut loader = SessionLoader::default();
    loader.start(PathBuf::from("no-such-folder/WINV26/20260827.csv"), true);
    assert!(loader.is_loading());

    let error = settled(&mut loader)
        .expect_err("a missing file never loads")
        .to_string();
    assert!(error.contains("20260827.csv"), "the file is named: {error}");
    assert!(
        error.contains('\n'),
        "the advice follows the error: {error}"
    );
    assert!(!loader.is_loading());
    assert!(loader.take().is_none(), "nothing to open");
    assert_eq!(loader.poll(), None, "one load ends once");
}

#[test]
fn a_loader_that_vanishes_says_so_and_stops_waiting() {
    let mut loader = SessionLoader::default();
    let (sender, receiver) = std::sync::mpsc::channel();
    loader.wait_on(receiver);
    assert_eq!(loader.poll(), None, "still running");
    assert!(loader.is_loading());

    drop(sender);
    assert_eq!(loader.poll(), Some(Err(LoadError::LoaderStopped)));
    assert!(!loader.is_loading());
}

/// A tape is never downloaded over, run-up or not — a day before, a
/// broker that served none, a hand-corrected file. One without its run-up
/// is skipped all the same, and its row says so.
#[test]
fn a_tape_without_its_run_up_is_skipped_and_labelled() {
    let (mut panel, log) = panel_picking(&["2026-08-27", "2026-08-28", "2026-08-31"], false);
    panel.folder_rescanned();
    let mut folder = tapes_only(&["2026-08-27"]);
    folder
        .sessions
        .extend(library_holding(&["2026-08-28"]).sessions);
    panel.pump(Some(&folder), true);
    assert!(
        panel.days.held.contains("2026-08-27"),
        "a tape alone is held"
    );
    assert!(panel.days.held.contains("2026-08-28"));

    panel.download("replay");
    assert_eq!(asked(&log), ["2026-08-31"], "neither tape is fetched over");
    assert_eq!(
        statuses(&panel)[..2],
        [
            DayStatus::AlreadyHere { run_up: false },
            DayStatus::AlreadyHere { run_up: true },
        ]
    );
}

#[test]
fn a_short_run_up_is_said_on_its_row() {
    let (mut panel, _) = panel_picking(&["2026-08-27", "2026-08-28"], false);
    panel.download("replay");
    land(
        &mut panel,
        vec![
            ReplayAnswer::Progress {
                trades: 40,
                bytes: None,
                total_bytes: None,
            },
            ReplayAnswer::Context {
                sessions: 2,
                complete: false,
            },
            done("20260827"),
        ],
    );
    let batch = panel.days.batch().expect("a batch");
    let asked = batch.template().context_sessions;
    let line = batch.rows()[0].line(asked);
    assert!(line.contains(&format!("run-up 2 of {asked}")), "{line}");
}

/// An unknown clock in a queue gets the answer one day gets: the control,
/// a stated default, and a fix pointing at it — never a command-line flag.
#[test]
fn a_clock_refusal_in_a_queue_points_at_the_clock_control() {
    let (mut panel, log) = panel_picking(&["2026-08-27", "2026-08-28"], false);
    panel.download("replay");
    land(&mut panel, vec![clock_refusal()]);
    assert!(panel.ask.is_some());
    assert_eq!(panel.request(None, 0, PathBuf::new()).answers.len(), 1);
    let DayStatus::Refused { fix: Some(fix), .. } = &statuses(&panel)[0] else {
        panic!("refused with a fix: {:?}", statuses(&panel));
    };
    assert!(fix.contains("Pick the broker clock"), "{fix}");
    assert!(
        fix.contains("press Download again"),
        "a look-up would clear the picks: {fix}"
    );
    assert!(!fix.contains("--utc-offset-s"), "{fix}");
    assert_eq!(statuses(&panel)[1], DayStatus::NotTried);
    assert_eq!(asked(&log), ["2026-08-27"]);

    // The clock picked, Download again asks for every day, not-tried ones
    // included, in that clock.
    panel.answer = Some("0".to_string());
    panel.download("replay");
    assert_eq!(asked(&log), ["2026-08-27", "2026-08-27"]);
    land(&mut panel, vec![done("20260827")]);
    assert_eq!(asked(&log), ["2026-08-27", "2026-08-27", "2026-08-28"]);
    let requests = log.lock().expect("one test thread").clone();
    assert!(requests[1..].iter().all(|r| r.answers[0].1 == "0"));
}

#[test]
fn download_is_off_when_every_picked_day_is_here() {
    let (mut panel, _) = panel_picking(&["2026-08-27", "2026-08-28"], false);
    panel.folder_rescanned();
    panel.pump(Some(&library_holding(&["2026-08-27", "2026-08-28"])), true);
    assert!(panel.days.nothing_to_fetch());
}

#[test]
fn several_days_never_fetch_the_day_before_and_the_note_says_why() {
    let (mut panel, _) = panel_picking(&["2026-08-28", "2026-08-31"], false);
    after_a_frame(&mut panel);
    assert_eq!(panel.day_before_to_fetch(), None);
    assert!(
        panel.day_before_note().starts_with("Off with several days"),
        "{}",
        panel.day_before_note()
    );
}

#[test]
fn a_new_look_up_clears_the_picked_days() {
    let (mut panel, _) = panel_picking(&["2026-08-28", "2026-08-31"], false);
    panel.probe("replay");
    assert!(panel.days.selection.is_empty());
}

/// As a click on a downloaded day of `symbol` does.
fn choose_and_pick(panel: &mut GetDataPanel, provider: &str, symbol: &str) {
    panel.choose(provider, symbol, None);
    let saved = std::iter::once("2026-08-31".to_owned()).collect();
    panel
        .days
        .selection
        .press("2026-08-31", &saved, false, false);
}

/// Play asks for one day; whatever moves the user on leaves the landed day
/// saved and the chart as it was.
#[test]
fn a_day_play_asked_for_plays_only_while_it_is_still_wanted() {
    type Act = fn(&mut GetDataPanel);
    let rows: [(&str, Act, bool); 7] = [
        ("waited", |_| {}, true),
        ("left the page", GetDataPanel::forget_play, false),
        ("another day", |p| p.days.selection.clear(), false),
        ("then Download", |p| p.download("replay"), false),
        ("cancelled", GetDataPanel::cancel, false),
        (
            "another market, its same day picked",
            |p| choose_and_pick(p, &p.provider.clone(), "WDOU26"),
            false,
        ),
        (
            "another source, its same day picked",
            |p| choose_and_pick(p, "other", &p.symbol.clone()),
            false,
        ),
    ];
    for (row, act, plays) in rows {
        let (mut panel, _) = panel_picking(&["2026-08-31"], false);
        panel.set_day_before(false);
        panel.download_and_play("replay");
        act(&mut panel);
        panel.phase = Phase::Running { ticks: 0 };
        land(&mut panel, vec![done("20260831")]);
        assert_eq!(panel.take_play(), plays, "row {row}");
    }
}

#[test]
fn a_cancelled_download_says_cancelled() {
    let (mut panel, _) = panel_picking(&["2026-08-31"], false);
    panel.download("replay");
    let (sender, events) = std::sync::mpsc::channel::<ReplayAnswer>();
    panel.job = Some(DownloadJob::stopped_for_test(events));
    panel.cancel();
    drop(sender);
    panel.poll();
    let Phase::Failed { headline, fix } = &panel.phase else {
        panic!("not the failed phase");
    };
    assert_eq!((headline.as_str(), fix), ("Cancelled.", &None));
}
