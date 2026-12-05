use super::*;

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

#[test]
fn load_day_retains_the_days_readings() {
    let dir = ScratchDir::new("deals-execute-load");
    let (mut earlier, _) =
        Recording::open(&dir.path().join("WINV26"), "WINV26", "2026-09-02", -180).unwrap();
    earlier.append(sample(1_788_350_400_000, 10), 0).unwrap();
    earlier.flush().unwrap();
    drop(earlier);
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
