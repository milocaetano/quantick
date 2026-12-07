use super::*;

use std::path::PathBuf;

use crate::recorder::{RecState, Recording};
use crate::scratch::ScratchDir;

/// 2026-09-03, 09:02:47 UTC-3.
const MORNING_MS: i64 = 1_788_436_967_023;

fn sample(time_ms: i64, session_deals: u64) -> DealSample {
    DealSample {
        time_ms,
        session_deals,
    }
}

/// A recorder over `dir` that can count, in UTC-3.
fn recorder(dir: &ScratchDir) -> DealRecorder {
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_timezone(-180);
    rec.set_available(true);
    rec
}

#[test]
fn start_retains_the_resumed_day() {
    let dir = ScratchDir::new("deals-execute-start");
    let mut first = recorder(&dir);
    first.start(MORNING_MS);
    first.observe(sample(MORNING_MS, 1_990), MORNING_MS);
    first.stop();

    let mut second = recorder(&dir);
    assert_eq!(
        second.execute(DealRecordingAction::Start, MORNING_MS + 60_000),
        DealEffect::Retain(vec![sample(MORNING_MS, 1_990)])
    );
    assert_eq!(second.state(None), RecState::Recording);
}

/// A folder holding one recorded day before [`MORNING_MS`]'s: 2026-09-02.
fn with_an_earlier_day(label: &str) -> ScratchDir {
    let dir = ScratchDir::new(label);
    let (mut earlier, _) =
        Recording::open(&dir.path().join("WINV26"), "WINV26", "2026-09-02", -180).unwrap();
    earlier.append(sample(1_788_350_400_000, 10), 0).unwrap();
    earlier.flush().unwrap();
    dir
}

#[test]
fn load_day_retains_the_days_readings() {
    let dir = with_an_earlier_day("deals-execute-load");
    let mut rec = recorder(&dir);
    assert_eq!(
        rec.execute(DealRecordingAction::LoadDay(0), MORNING_MS),
        DealEffect::Retain(vec![sample(1_788_350_400_000, 10)])
    );
}

/// The actions that retain nothing: each row names what the host is left.
#[test]
fn the_other_actions_retain_nothing() {
    let dir = ScratchDir::new("deals-execute-rest");
    let rows = [
        (DealRecordingAction::Stop, DealEffect::Nothing),
        (DealRecordingAction::ShowAsTrades, DealEffect::ShowAsTrades),
        (
            DealRecordingAction::OpenFolder,
            DealEffect::Reveal(dir.path().to_path_buf()),
        ),
    ];
    for (action, expected) in rows {
        let mut rec = recorder(&dir);
        rec.start(MORNING_MS);
        assert_eq!(rec.execute(action, MORNING_MS), expected, "{action:?}");
    }
    let mut rec = recorder(&dir);
    rec.start(MORNING_MS);
    rec.execute(DealRecordingAction::Stop, MORNING_MS);
    assert_ne!(rec.state(None), RecState::Recording, "a stop stops");
}

/// The control plane's start reads the refusal as a value; the recorder's
/// own line stays for what the button did, which here is nothing.
#[test]
fn try_execute_refuses_an_unconfigured_start_without_writing_the_error_line() {
    let mut rec = DealRecorder::placeholder("WINV26");
    assert_eq!(
        rec.try_execute(DealRecordingAction::Start, MORNING_MS),
        Err(DealRecordingError::NotConfigured)
    );
    assert_eq!(rec.view(None).error, None);
}

#[test]
fn try_execute_refuses_the_active_day() {
    let dir = ScratchDir::new("deals-try-active");
    let mut first = recorder(&dir);
    first.start(MORNING_MS);
    first.observe(sample(MORNING_MS, 1_990), MORNING_MS);
    first.stop();
    let mut rec = recorder(&dir);
    rec.start(MORNING_MS + 60_000);
    let view = rec.view(None);
    let today = view
        .days
        .iter()
        .position(|day| day.day == "2026-09-03")
        .expect("the day being recorded is listed");
    assert_eq!(
        rec.try_execute(DealRecordingAction::LoadDay(today), MORNING_MS),
        Err(DealRecordingError::ActiveDay("2026-09-03".to_owned()))
    );
    assert_eq!(rec.view(None).error, None);
    assert_eq!(rec.state(None), RecState::Recording, "still recording");
}

/// A day loaded and a recording started in one act: the day's readings
/// reach the panes and the recorder writes today's file.
#[test]
fn load_day_and_start_loads_the_day_and_records() {
    let dir = with_an_earlier_day("deals-load-start");
    let mut rec = recorder(&dir);
    assert_eq!(
        rec.try_execute(DealRecordingAction::LoadDayAndStart(0), MORNING_MS),
        Ok(DealEffect::Retain(vec![sample(1_788_350_400_000, 10)]))
    );
    assert_eq!(rec.view(None).loaded_days, ["2026-09-02"]);
    assert_eq!(rec.state(None), RecState::Recording);
}

/// A start the recorder refuses takes the load with it: no day loaded, no
/// recording, and the start's refusal is the answer. Each row names how the
/// start is refused: before it opens a file, or by the file it cannot open.
#[test]
fn a_refused_start_leaves_no_day_loaded() {
    type Refuse = fn(&mut DealRecorder, &ScratchDir);
    type Expected = fn(&DealRecordingError) -> bool;
    let rows: [(&str, Refuse, Expected); 3] = [
        (
            "not configured",
            |rec, _| rec.configured = false,
            |refusal| *refusal == DealRecordingError::NotConfigured,
        ),
        (
            "no counter",
            |rec, _| rec.set_available(false),
            |refusal| *refusal == DealRecordingError::CounterUnavailable,
        ),
        (
            "today's file cannot be opened",
            |_, dir| block_todays_file(dir),
            |refusal| matches!(refusal, DealRecordingError::Storage(_)),
        ),
    ];
    for (row, refuse, expected) in rows {
        let dir = with_an_earlier_day("deals-load-start-refused");
        let mut rec = recorder(&dir);
        refuse(&mut rec, &dir);
        let answer = rec.try_execute(DealRecordingAction::LoadDayAndStart(0), MORNING_MS);
        assert!(
            answer.as_ref().is_err_and(expected),
            "{row}: the start's refusal is the answer, got {answer:?}"
        );
        let view = rec.view(None);
        assert!(view.loaded_days.is_empty(), "{row}: {:?}", view.loaded_days);
        let state = rec.state(None);
        assert!(
            !matches!(state, RecState::Recording | RecState::Recorded),
            "{row}: neither recording nor recorded, got {state:?}"
        );
    }
}

/// A folder where today's file goes, so the open [`MORNING_MS`]'s start
/// makes fails.
fn block_todays_file(dir: &ScratchDir) {
    std::fs::create_dir(dir.path().join("WINV26/2026-09-03.deals")).unwrap();
}

/// A start refused because today's file cannot be opened decides nothing:
/// record-by-default is still to be applied, whether the start came alone
/// or with a day. Each row names the act.
#[test]
fn a_start_refused_by_its_file_leaves_record_by_default_due() {
    for action in [
        DealRecordingAction::Start,
        DealRecordingAction::LoadDayAndStart(0),
    ] {
        let dir = with_an_earlier_day("deals-refused-default");
        let mut rec = recorder(&dir);
        rec.set_default(true);
        block_todays_file(&dir);
        let answer = rec.try_execute(action, MORNING_MS);
        assert!(
            matches!(answer, Err(DealRecordingError::Storage(_))),
            "{action:?}: the file's refusal is the answer, got {answer:?}"
        );
        assert!(
            rec.auto_start_due(),
            "{action:?}: record-by-default is still to be applied"
        );
    }
}

/// The default the drain applies is spent even when today's file will not
/// open: the drain does not retry the open every frame; REC pressed again
/// does.
#[test]
fn a_default_whose_file_will_not_open_is_tried_once() {
    let dir = with_an_earlier_day("deals-tick-refused");
    let mut rec = recorder(&dir);
    rec.set_default(true);
    block_todays_file(&dir);
    assert!(rec.tick(true, MORNING_MS).is_empty());
    assert!(rec.view(None).error.is_some(), "the open said why");
    assert!(!rec.auto_start_due(), "the default was applied once");
}

/// Every action the recorder accepts leaves the host the same effect by
/// either path. Each side runs on its own folder, so a folder reveal names
/// the side's own.
#[test]
fn try_execute_and_execute_agree_on_every_accepted_action() {
    for action in [
        DealRecordingAction::Start,
        DealRecordingAction::Stop,
        DealRecordingAction::ShowAsTrades,
        DealRecordingAction::OpenFolder,
        DealRecordingAction::LoadDay(0),
        DealRecordingAction::LoadDayAndStart(0),
    ] {
        let (left, right) = (
            with_an_earlier_day("deals-agree-execute"),
            with_an_earlier_day("deals-agree-try"),
        );
        let own_folder = |effect, dir: &ScratchDir| match effect {
            DealEffect::Reveal(path) if path == dir.path() => DealEffect::Reveal(PathBuf::new()),
            other => other,
        };
        let executed = recorder(&left).execute(action, MORNING_MS);
        let tried = recorder(&right)
            .try_execute(action, MORNING_MS)
            .unwrap_or_else(|error| panic!("{action:?} is accepted: {error}"));
        assert_eq!(
            own_folder(tried, &right),
            own_folder(executed, &left),
            "{action:?}"
        );
    }
}

#[test]
fn retarget_keeps_a_recorder_already_on_the_market() {
    let dir = ScratchDir::new("deals-retarget-keep");
    let mut rec = recorder(&dir).for_feed("b3");
    rec.start(MORNING_MS);
    rec.retarget(("b3", "WINV26"), 60, false, |_| {
        panic!("a recorder on the market is kept")
    });
    assert_eq!(rec.state(None), RecState::Recording);
    assert_eq!(rec.view(None).tz_minutes, 60, "the timezone still moves");
}

/// A feed switch under one symbol: the old file is closed with what it
/// wrote, and the new recorder starts from the scan the old one made.
#[test]
fn retarget_stops_the_old_recorder_and_carries_its_day_cache() {
    let dir = with_an_earlier_day("deals-retarget-switch");
    let mut rec = recorder(&dir).for_feed("b3");
    rec.start(MORNING_MS);
    rec.observe(sample(MORNING_MS, 1_990), MORNING_MS);
    let mut carried = 0;
    rec.retarget(("mt5", "WINV26"), 60, true, |cache| {
        carried = cache.len();
        DealRecorder::with_cache("WINV26", dir.path().to_path_buf(), true, cache).for_feed("mt5")
    });
    assert!(carried > 0, "the scan cache travels");
    assert!(rec.is_for("mt5", "WINV26"));
    assert_eq!(rec.view(None).tz_minutes, 60);
    assert!(rec.auto_start_due(), "told the feed counts deals");
    let mut resumed = recorder(&dir);
    resumed.set_timezone(-180);
    assert_eq!(
        resumed.start(MORNING_MS + 60_000),
        vec![sample(MORNING_MS, 1_990)],
        "the old recorder flushed its day before it went"
    );
}
