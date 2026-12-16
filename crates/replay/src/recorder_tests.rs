use super::*;

use crate::deals::HEADER;
use crate::scratch::ScratchDir;

/// A recording folder of the test's own, gone with the value.
fn scratch(name: &str) -> ScratchDir {
    ScratchDir::new(&format!("deals-{name}"))
}

fn sample(time_ms: i64, session_deals: u64) -> DealSample {
    DealSample {
        time_ms,
        session_deals,
    }
}

/// 2026-09-04 02:00:00 UTC: 23:00:00 on the 3rd in UTC-3.
const LATE_EVENING_BRT_MS: i64 = 1_788_487_200_000;

/// Two feeds can list one symbol; a tab that switches feed under it gets
/// a new recorder rather than appending the second feed's counter to the
/// first one's file.
/// A recorder still writing says so across a feed reload, which resets
/// the capabilities until the next hello.
#[test]
fn a_reload_that_forgets_the_counter_for_a_moment_keeps_recording() {
    let dir = scratch("reload-state");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_available(true);
    rec.start(LATE_EVENING_BRT_MS);
    rec.observe(sample(LATE_EVENING_BRT_MS, 10), LATE_EVENING_BRT_MS);
    rec.set_available(false);
    assert_eq!(rec.state(None), RecState::Recording);
    rec.stop();
    assert_eq!(rec.state(None), RecState::Unsupported);
}

/// A source that declares no counter has nothing to record: a start
/// reached through the control plane is refused with its reason.
#[test]
fn a_start_on_a_source_with_no_counter_is_refused() {
    let dir = scratch("no-counter-start");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_available(false);
    assert!(rec.start(LATE_EVENING_BRT_MS).is_empty());
    assert_eq!(rec.state(None), RecState::Unsupported);
    assert!(rec.view(None).error.is_some());
    assert!(rec.view(None).path.is_none(), "no file was opened");
}

/// A reading left over from last night does not name today's file.
#[test]
fn a_stale_reading_does_not_name_the_days_file() {
    let dir = scratch("stale-day");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_timezone(-180);
    rec.set_available(true);
    rec.observe(sample(LATE_EVENING_BRT_MS, 10), LATE_EVENING_BRT_MS);
    // The next morning, 08:50 in UTC-3, REC is pressed by hand.
    let morning = LATE_EVENING_BRT_MS + 9 * 3_600_000 + 50 * 60_000;
    rec.start(morning);
    let view = rec.view(None);
    let name = view.path.as_ref().and_then(|p| p.file_name()).unwrap();
    assert_eq!(name.to_string_lossy(), "2026-09-04.deals");
}

/// Closing a day lists it from what the recorder wrote, and the list
/// says exactly what a scan that read the file back would.
#[test]
fn a_closed_day_is_listed_without_reading_it_back() {
    let dir = scratch("close-cache");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_timezone(-180);
    rec.set_available(true);
    rec.start(LATE_EVENING_BRT_MS);
    for i in 0..5 {
        rec.observe(sample(LATE_EVENING_BRT_MS + i * 1_000, 10 + i as u64), 0);
    }
    rec.stop();
    let listed = rec.view(None).days.to_vec();
    let mut cold = DayCache::new();
    let scanned = scan_days(dir.path(), "WINV26", &mut cold).to_vec();
    assert_eq!(listed, scanned);
    assert_eq!(listed[0].samples, 5);
}

/// The readings a replay puts aside come back whole.
#[test]
fn the_stash_round_trips_and_an_empty_one_keeps_what_was_put_aside() {
    let mut rec = DealRecorder::placeholder("WINV26");
    rec.stash(vec![sample(1, 1), sample(2, 2)]);
    // A second replay opened over the first hands in empty panes.
    rec.stash(Vec::new());
    assert_eq!(rec.take_stash(), vec![sample(1, 1), sample(2, 2)]);
    assert!(rec.take_stash().is_empty());
}

/// A start refused before the hello does not spend the config's
/// default: the counter arrives, and the default fires as configured.
#[test]
fn a_refused_start_does_not_spend_the_default() {
    let dir = scratch("refused-default");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), true);
    rec.set_available(false);
    assert!(rec.start(LATE_EVENING_BRT_MS).is_empty());
    rec.set_available(true);
    assert!(rec.auto_start_due(), "the default is still to be applied");
}

/// A reading that rotates the recording into a day whose file exists
/// hands that file's readings back, as a start does: the panes hold
/// what the file holds.
#[test]
fn a_rotation_into_an_existing_day_hands_its_readings_back() {
    let dir = scratch("rotate-existing");
    let (mut earlier, _) =
        Recording::open(&dir.path().join("WINV26"), "WINV26", "2026-09-04", -180).unwrap();
    earlier
        .append(sample(LATE_EVENING_BRT_MS + 4 * 3_600_000, 7), 0)
        .unwrap();
    earlier.flush().unwrap();
    drop(earlier);

    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_timezone(-180);
    rec.set_available(true);
    rec.start(LATE_EVENING_BRT_MS);
    assert!(rec.observe(sample(LATE_EVENING_BRT_MS, 10), 0).is_empty());
    // 01:00 on the 4th in UTC-3: the next day's file, which exists.
    let resumed = rec.observe(sample(LATE_EVENING_BRT_MS + 2 * 3_600_000, 12), 0);
    assert_eq!(
        resumed,
        vec![sample(LATE_EVENING_BRT_MS + 4 * 3_600_000, 7)]
    );
}

/// The day being recorded cannot be loaded as a recorded day: its
/// readings are on the chart, and "recorded" after a Stop would lie.
#[test]
fn the_day_being_recorded_is_not_loadable() {
    let dir = scratch("load-recording-day");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_timezone(-180);
    rec.set_available(true);
    rec.start(LATE_EVENING_BRT_MS);
    rec.observe(sample(LATE_EVENING_BRT_MS, 10), 0);
    rec.stop();
    assert_eq!(rec.view(None).days.len(), 1);
    rec.start(LATE_EVENING_BRT_MS + 1_000);
    assert!(rec.load_day(0).is_empty());
    assert!(rec.view(None).loaded_days.is_empty());
    assert!(rec.view(None).error.is_some());
    assert_eq!(rec.state(None), RecState::Recording);
}

/// A reading drained before the default fired — the same frame as the
/// hello — is the file's first line, not the one a restart starts after.
#[test]
fn a_start_writes_the_reading_already_in_hand() {
    let dir = scratch("start-writes-latest");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), true);
    rec.set_timezone(-180);
    rec.set_available(true);
    rec.observe(sample(LATE_EVENING_BRT_MS, 10), LATE_EVENING_BRT_MS);
    assert!(rec.auto_start_due());
    rec.start(LATE_EVENING_BRT_MS + 20);
    rec.observe(
        sample(LATE_EVENING_BRT_MS + 31_000, 12),
        LATE_EVENING_BRT_MS + 31_000,
    );
    rec.stop();
    let path = dir.path().join("WINV26").join("2026-09-03.deals");
    let file = read_file(&path).unwrap();
    assert_eq!(
        file.samples,
        vec![
            sample(LATE_EVENING_BRT_MS, 10),
            sample(LATE_EVENING_BRT_MS + 31_000, 12)
        ]
    );
}

/// A reading stamped behind the file's last line — a bridge restarted
/// with another clock offset — is written, not skipped: the chart cuts
/// from it, and the file holds what the chart holds.
#[test]
fn a_reading_behind_the_last_line_is_written() {
    let dir = scratch("behind-last");
    let (mut recording, _) =
        Recording::open(&dir.path().join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
    recording.append(sample(1_000_000, 10), 0).unwrap();
    recording.append(sample(100_000, 12), 0).unwrap();
    recording.flush().unwrap();
    let file = read_file(&dir.path().join("WINV26").join("2026-09-03.deals")).unwrap();
    assert_eq!(
        file.samples,
        vec![sample(1_000_000, 10), sample(100_000, 12)]
    );
}

/// A loaded day beside a moving live counter is a chart counting live:
/// Off, and the chip says "not written to disk", not "recorded".
#[test]
fn a_loaded_day_beside_a_live_counter_is_not_recorded() {
    let dir = scratch("loaded-beside-live");
    let (mut earlier, _) =
        Recording::open(&dir.path().join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
    earlier.append(sample(1_788_436_800_000, 10), 0).unwrap();
    earlier.flush().unwrap();
    drop(earlier);
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_available(true);
    assert!(!rec.load_day(0).is_empty());
    assert_eq!(rec.state(None), RecState::Recorded, "nothing live yet");
    rec.observe(sample(LATE_EVENING_BRT_MS, 20), LATE_EVENING_BRT_MS);
    assert_eq!(
        rec.state(Some(LATE_EVENING_BRT_MS + 1_000)),
        RecState::Off,
        "the live counter is what the bars cut from"
    );
    assert_eq!(
        rec.state(Some(LATE_EVENING_BRT_MS + STALE_AFTER_MS + 1)),
        RecState::Recorded,
        "and once it stops, the loaded day is what is on screen"
    );
}

/// A reading stamped behind the open file's day stays in the open file:
/// the day rotates forward only.
#[test]
fn the_day_rotates_forward_only() {
    let dir = scratch("forward-only");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_timezone(-180);
    rec.set_available(true);
    // 01:00 on the 4th in UTC-3 opens the 4th's file.
    let early = LATE_EVENING_BRT_MS + 2 * 3_600_000;
    rec.start(early);
    rec.observe(sample(early, 10), early);
    // A reading stamped an hour behind — the 3rd, 23:00 — lands there.
    rec.observe(sample(LATE_EVENING_BRT_MS, 12), early + 1_000);
    let view = rec.view(None);
    let name = view.path.as_ref().and_then(|p| p.file_name()).unwrap();
    assert_eq!(name.to_string_lossy(), "2026-09-04.deals");
    assert_eq!(view.written, 2);
}

#[test]
fn a_recorder_is_for_one_feed_and_one_symbol() {
    let dir = scratch("feed-key");
    let rec =
        DealRecorder::new("WINV26", dir.path().to_path_buf(), false).for_feed("metatrader-b3");
    assert!(rec.is_for("metatrader-b3", "WINV26"));
    assert!(!rec.is_for("metatrader-tickmill", "WINV26"));
    assert!(!rec.is_for("metatrader-b3", "WINQ26"));
    assert!(!DealRecorder::placeholder("WINV26").is_for("", "WINV26"));
}

/// A restart resumes today's file; Stop afterwards is Off — the chart
/// keeps counting live — never "recorded", which says nothing is.
#[test]
fn a_stop_after_a_resume_is_off_not_recorded() {
    let dir = scratch("resume-stop");
    let day = day_of(LATE_EVENING_BRT_MS, -180);
    let (mut earlier, _) =
        Recording::open(&dir.path().join("WINV26"), "WINV26", &day, -180).unwrap();
    earlier.append(sample(LATE_EVENING_BRT_MS, 10), 0).unwrap();
    earlier.flush().unwrap();
    drop(earlier);

    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_timezone(-180);
    rec.set_available(true);
    let resumed = rec.start(LATE_EVENING_BRT_MS + 60_000);
    assert_eq!(resumed, vec![sample(LATE_EVENING_BRT_MS, 10)]);
    assert!(
        rec.view(None).loaded_days.is_empty(),
        "a resumed day is not a loaded one"
    );
    assert!(
        rec.view(None).deal_count_available(),
        "its readings are on the chart"
    );
    rec.stop();
    assert_eq!(rec.state(None), RecState::Off);
}

/// The display timezone names the day's file when it opens; changing it
/// while the file is open does not rotate the recording into a second
/// file for the same session.
#[test]
fn a_timezone_change_mid_session_keeps_the_days_file() {
    let dir = scratch("tz-change");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_timezone(-180);
    rec.set_available(true);
    rec.start(LATE_EVENING_BRT_MS);
    rec.observe(sample(LATE_EVENING_BRT_MS, 10), LATE_EVENING_BRT_MS);
    // The trader switches the view to UTC, where it is already the 4th.
    rec.set_timezone(0);
    rec.observe(
        sample(LATE_EVENING_BRT_MS + 1_000, 12),
        LATE_EVENING_BRT_MS + 1_000,
    );
    let view = rec.view(None);
    let name = view.path.as_ref().and_then(|p| p.file_name()).unwrap();
    assert_eq!(name.to_string_lossy(), "2026-09-03.deals");
    assert_eq!(view.written, 2, "both readings went to the one file");
}

/// With no bridge connected — a weekend, the pre-open — a day recorded
/// earlier is still listed and still opens.
#[test]
fn a_recorded_day_opens_with_no_counter_declared() {
    let dir = scratch("offline-day");
    let (mut earlier, _) =
        Recording::open(&dir.path().join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
    earlier.append(sample(1_788_436_800_000, 10), 0).unwrap();
    earlier.flush().unwrap();
    drop(earlier);

    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), true);
    rec.set_available(false);
    let view = rec.view(None);
    assert_eq!(view.state, RecState::Unsupported);
    assert!(view.supported(), "the day on disk keeps the control drawn");
    assert_eq!(view.days.len(), 1);
    assert!(!rec.auto_start_due(), "nothing to record without a counter");

    let loaded = rec.load_day(0);
    assert_eq!(loaded, vec![sample(1_788_436_800_000, 10)]);
    assert_eq!(rec.state(None), RecState::Recorded);
}

#[test]
fn counts_and_clocks_read_as_the_mock_writes_them() {
    assert_eq!(fmt_count(0), "0");
    assert_eq!(fmt_count(999), "999");
    assert_eq!(fmt_count(2_301_455), "2 301 455");
    // 2026-09-03 12:00:00 UTC is 09:00:00 in UTC-3.
    assert_eq!(fmt_hms(1_788_436_800_000, -180), "09:00:00");
    assert_eq!(day_of(1_788_436_800_000, -180), "2026-09-03");
    // Two hours after midnight UTC is still the day before in UTC-3.
    assert_eq!(day_of(1_788_487_200_000, -180), "2026-09-03");
    assert_eq!(day_of(1_788_487_200_000, 0), "2026-09-04");
}

#[test]
fn a_file_round_trips_through_the_delta_encoding() {
    let dir = scratch("roundtrip");
    let (mut recording, existing) =
        Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
    assert!(existing.is_empty());
    let written = [
        sample(1_788_436_967_023, 1_990),
        sample(1_788_436_967_043, 2_003),
        sample(1_788_436_967_100, 2_010),
        // A rollover: the counter went down.
        sample(1_788_436_967_200, 7),
    ];
    for s in written {
        recording.append(s, 0).unwrap();
    }
    recording.flush().unwrap();
    let read = read_file(&recording.path).unwrap();
    assert_eq!(read.symbol, "WINV26");
    assert_eq!(read.day, "2026-09-03");
    assert_eq!(read.samples, written);
    let text = fs::read_to_string(&recording.path).unwrap();
    assert!(text.starts_with("# quantick-deals v1 symbol=WINV26 day=2026-09-03 tz_minutes=-180\n"));
    assert!(
        text.contains("\n+20 +13\n"),
        "deltas, not absolutes: {text}"
    );
    assert!(
        text.contains("\n+100 -2003\n"),
        "a drop is written as one: {text}"
    );
}

#[test]
fn a_restart_resumes_the_days_file_and_writes_no_line_twice() {
    let dir = scratch("resume");
    let now = 1_788_436_967_023; // 2026-09-03, 09:02:47 UTC-3
    let mut first = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    first.set_timezone(-180);
    first.set_available(true);
    assert!(first.start(now).is_empty(), "nothing recorded yet");
    first.observe(sample(now, 1_990), now);
    first.observe(sample(now + 20, 2_003), now + 20);
    first.stop();

    let mut second = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    second.set_timezone(-180);
    second.set_available(true);
    let resumed = second.start(now + 60_000);
    assert_eq!(resumed, vec![sample(now, 1_990), sample(now + 20, 2_003)]);
    // The feed re-delivers the reading the first run stopped at, then
    // moves on: only the new one reaches the file.
    second.observe(sample(now + 20, 2_003), now + 60_000);
    second.observe(sample(now + 40, 2_011), now + 60_000);
    second.stop();
    let read = read_file(&dir.join("WINV26").join("2026-09-03.deals")).unwrap();
    assert_eq!(
        read.samples,
        vec![
            sample(now, 1_990),
            sample(now + 20, 2_003),
            sample(now + 40, 2_011)
        ]
    );
}

#[test]
fn the_scan_lists_days_with_their_coverage() {
    let dir = scratch("scan");
    let day1 = 1_788_436_800_000; // 2026-09-03 09:00:00 UTC-3
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_timezone(-180);
    rec.set_available(true);
    rec.start(day1);
    rec.observe(sample(day1, 12), day1);
    rec.observe(sample(day1 + 33_903_000, 5_821_205), day1);
    // Midnight passes in the display timezone: a new file.
    let day2 = day1 + 86_400_000 + 3_600_000;
    rec.observe(sample(day2, 400_000), day2);
    rec.observe(sample(day2 + 1_000, 400_100), day2);
    rec.stop();

    let view = rec.view(None);
    let days = &view.days;
    assert_eq!(days.len(), 2, "{days:?}");
    assert_eq!(days[0].day, "2026-09-03");
    assert!(days[0].started_at_open());
    assert_eq!(
        days[0].coverage(-180),
        "09:00:00 – 18:25:03 · 5 821 205 deals"
    );
    assert_eq!(days[0].label(-180), "from open");
    assert_eq!(days[1].day, "2026-09-04");
    assert_eq!(days[1].label(-180), "from 10:00:00");

    let loaded = rec.load_day(0);
    assert_eq!(loaded.len(), 2);
    let view = rec.view(None);
    assert_eq!(view.state, RecState::Recorded);
    assert_eq!(view.button_label(), "RECORDED · 2026-09-03");
}

#[test]
fn the_default_starts_once_and_a_hand_that_stopped_it_is_respected() {
    let dir = scratch("default");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), true);
    assert!(!rec.auto_start_due(), "not before the feed can count");
    rec.set_available(true);
    assert!(rec.auto_start_due());
    rec.start(0);
    assert_eq!(rec.state(None), RecState::Recording);
    assert!(!rec.auto_start_due());
    rec.stop();
    assert!(
        !rec.auto_start_due(),
        "stopped by a hand: the default does not restart it"
    );
}

/// The drain's tick waits for the counter, starts the default once, and
/// hands back what a resumed day held.
#[test]
fn the_tick_starts_the_default_once_the_feed_can_count() {
    let dir = scratch("tick");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), true);
    assert!(rec.tick(false, LATE_EVENING_BRT_MS).is_empty());
    assert_eq!(rec.state(None), RecState::Unsupported);
    rec.observe(sample(LATE_EVENING_BRT_MS, 10), LATE_EVENING_BRT_MS);
    rec.tick(true, LATE_EVENING_BRT_MS);
    assert_eq!(rec.state(None), RecState::Recording);
    rec.stop();
    rec.tick(true, LATE_EVENING_BRT_MS + 1_000);
    assert_eq!(rec.state(None), RecState::Off, "the default fires once");
    let resumed = rec.tick(true, LATE_EVENING_BRT_MS + 2_000);
    assert!(resumed.is_empty(), "nothing started, nothing resumed");
}

/// A replay holds no REC control and wears the no-count chip; the live
/// market gets its view back when the replay goes.
#[test]
fn a_replay_withholds_the_live_view_and_dims_the_chip() {
    let dir = scratch("replay-views");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    assert_eq!(rec.live_view(false, None), None, "no counter, no day");
    rec.set_available(true);
    assert_eq!(rec.live_view(false, None), Some(rec.view(None)));
    assert_eq!(rec.live_view(true, None), None);
    rec.start(LATE_EVENING_BRT_MS);
    assert_eq!(rec.chip_view(false, None), rec.view(None));
    let chip = rec.chip_view(true, None);
    assert_eq!(chip.state, RecState::Unsupported);
    assert!(chip.loaded_days.is_empty());
}

#[test]
fn checked_start_names_an_unavailable_counter_instead_of_reporting_success() {
    let dir = scratch("checked-unavailable");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);

    assert_eq!(
        rec.start_checked(0),
        Err(DealRecordingError::CounterUnavailable)
    );
    assert_eq!(rec.state(None), RecState::Unsupported);
}

#[test]
fn the_states_say_what_every_surface_says() {
    let dir = scratch("states");
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_timezone(-180);
    assert_eq!(rec.state(None), RecState::Unsupported);
    assert_eq!(rec.view(None).status_cell(), None);
    rec.set_available(true);
    assert_eq!(rec.state(None), RecState::Off);
    assert_eq!(rec.view(None).button_label(), "REC");
    // Readings arrive before a hand presses REC: counted, not written.
    let open = 1_788_436_800_000; // 09:00:00 in UTC-3
    rec.observe(sample(open, 2_000_000), 1_000);
    assert_eq!(rec.view(Some(open)).state, RecState::Off);
    assert!(rec.view(None).first_reading_ms == Some(open));
    assert!(rec.view(None).since_ms.is_none(), "nothing written yet");
    rec.start(open + 12_960_000); // 12:36
    assert_eq!(
        rec.view(None).button_label(),
        "REC · waiting for the counter",
        "started, but no reading has been written yet"
    );
    let pressed = open + 12_960_000;
    rec.observe(sample(pressed, 2_301_455), 2_000);
    let view = rec.view(Some(pressed + 100));
    assert_eq!(view.state, RecState::Recording);
    assert_eq!(
        view.button_label(),
        "REC 2 301 455 · 12:36:00",
        "since is where the file starts, not the first reading of the run"
    );
    assert_eq!(view.first_reading_ms, Some(open));
    assert!(view.status_cell().unwrap().ends_with("2026-09-03.deals"));
    // The tape kept printing four seconds past the newest reading.
    let view = rec.view(Some(pressed + STALE_AFTER_MS));
    assert_eq!(view.state, RecState::Stale);
    assert_eq!(view.button_label(), "REC · counter stale 90 s");
    // A quiet tape is not a stale counter.
    assert_eq!(rec.state(Some(pressed + 900)), RecState::Recording);
    assert_eq!(rec.state(None), RecState::Recording);
    rec.stop();
    assert_eq!(rec.state(Some(pressed + STALE_AFTER_MS)), RecState::Off);
}

/// A header write that failed leaves an empty file; a day that never
/// printed leaves a header-only file. The first is fresh again, the
/// second keeps its one header.
#[test]
fn an_empty_file_is_fresh_and_a_header_only_file_keeps_one_header() {
    let dir = scratch("empty");
    fs::create_dir_all(dir.join("WINV26")).unwrap();
    let path = dir.join("WINV26").join("2026-09-03.deals");
    fs::write(&path, "").unwrap();
    let (recording, existing) =
        Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
    assert!(existing.is_empty());
    drop(recording);
    let (recording, _) =
        Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
    drop(recording);
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches(HEADER).count(), 1, "{text}");
}

/// A crash in the middle of the header leaves an unterminated first
/// line: the reader keeps nothing, the writer cuts it away and starts
/// the day with one whole header, never none.
/// A header cut before its fields — `# quantick-de` — is not a bad
/// header the day refuses to open on; it is nothing, and the day starts
/// over with one whole header.
#[test]
fn a_header_torn_before_its_fields_starts_the_day_over() {
    let dir = scratch("torn-prefix");
    fs::create_dir_all(dir.join("WINV26")).unwrap();
    let path = dir.join("WINV26").join("2026-09-03.deals");
    fs::write(&path, "# quantick-de").unwrap();
    let (mut recording, existing) =
        Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
    assert!(existing.is_empty());
    recording.append(sample(100, 10), 0).unwrap();
    recording.flush().unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches(HEADER).count(), 1, "{text}");
    assert!(text.starts_with(HEADER), "{text}");
    assert_eq!(read_file(&path).unwrap().samples, vec![sample(100, 10)]);
}

#[test]
fn a_torn_header_resumes_with_one_whole_header() {
    let dir = scratch("torn-header");
    fs::create_dir_all(dir.join("WINV26")).unwrap();
    let path = dir.join("WINV26").join("2026-09-03.deals");
    fs::write(&path, "# quantick-deals v1 symbol=WINV26 day=2026-09-0").unwrap();
    let (mut recording, existing) =
        Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
    assert!(existing.is_empty());
    recording.append(sample(100, 10), 0).unwrap();
    recording.flush().unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches(HEADER).count(), 1, "{text}");
    assert!(
        text.ends_with(
            "
100 10
"
        ),
        "{text}"
    );
    assert_eq!(read_file(&path).unwrap().samples, vec![sample(100, 10)]);
}

#[test]
fn the_hook_reads_three_words_and_nothing_else() {
    assert_eq!(RecordingHook::parse(Some("on")), Some(RecordingHook::On));
    assert_eq!(RecordingHook::parse(Some("off")), Some(RecordingHook::Off));
    assert_eq!(
        RecordingHook::parse(Some("menu")),
        Some(RecordingHook::Menu)
    );
    assert_eq!(RecordingHook::parse(Some("yes")), None);
    assert_eq!(RecordingHook::parse(None), None);
    assert_eq!(RecordingHook::Menu.default_override(), None);
    assert_eq!(RecordingHook::Off.default_override(), Some(false));
}

#[test]
fn a_broken_file_is_refused_with_its_line_named() {
    let dir = scratch("broken");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bad.deals");
    fs::write(
        &path,
        "# quantick-deals v1 symbol=X day=2026-01-01\n+5 +1\n",
    )
    .unwrap();
    let error = read_file(&path).unwrap_err().to_string();
    assert!(error.contains("line 2"), "{error}");
    assert!(error.contains("before any absolute line"), "{error}");
}

/// A crash mid-write leaves a torn last line. The file reads back to
/// the line before it, and a writer that resumes cuts the tail away so
/// the next line lands after a complete one.
#[test]
fn a_torn_last_line_is_cut_away_rather_than_refusing_the_day() {
    let dir = scratch("torn");
    fs::create_dir_all(dir.join("WINV26")).unwrap();
    let path = dir.join("WINV26").join("2026-09-03.deals");
    fs::write(
        &path,
        "# quantick-deals v1 symbol=WINV26 day=2026-09-03 tz_minutes=-180\n100 10\n+20 +5\n+3",
    )
    .unwrap();
    let file = read_file(&path).unwrap();
    assert_eq!(file.samples, vec![sample(100, 10), sample(120, 15)]);
    let (mut recording, existing) =
        Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
    assert_eq!(existing.len(), 2);
    recording.append(sample(140, 21), 0).unwrap();
    recording.flush().unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.ends_with("+20 +5\n+20 +6\n"), "{text}");
}

/// Ticks share milliseconds across poll rounds, so two readings can
/// carry one time. The live chart joined prints to both; the file keeps
/// both, and the exact reading a resumed day re-delivers is kept once.
#[test]
fn two_readings_at_one_millisecond_are_both_written() {
    let dir = scratch("same-ms");
    let (mut recording, _) =
        Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
    recording.append(sample(100, 10), 0).unwrap();
    recording.append(sample(100, 10), 0).unwrap();
    recording.append(sample(100, 13), 0).unwrap();
    recording.append(sample(90, 20), 0).unwrap();
    recording.flush().unwrap();
    let read = read_file(&recording.path).unwrap();
    // The older reading is written too: the chart holds it, and the file
    // holds what the chart cut from, in arrival order.
    assert_eq!(
        read.samples,
        vec![sample(100, 10), sample(100, 13), sample(90, 20)]
    );
}

/// A file that cannot be opened is reported once, not retried on every
/// reading — fifty rescans a second on the UI thread is a frozen chart.
#[test]
fn a_failed_open_is_not_retried_per_reading() {
    let dir = scratch("locked");
    // The symbol's folder is a file, so the folder cannot be created.
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("WINV26"), "not a folder").unwrap();
    let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
    rec.set_available(true);
    rec.start(1_788_436_800_000);
    let first = rec
        .view(None)
        .error
        .clone()
        .expect("the open failed and said so");
    assert_eq!(rec.state(None), RecState::Off, "not recording, and says so");
    rec.observe(sample(1_788_436_800_000, 1), 0);
    rec.observe(sample(1_788_436_800_020, 2), 0);
    assert_eq!(rec.view(None).error, Some(first));
    assert!(rec.view(None).path.is_none());
    assert_eq!(
        rec.state(Some(1_788_436_800_020 + STALE_AFTER_MS)),
        RecState::Off
    );
}

/// One `resolve_dir` case: its name, the override, the config, the home if
/// the test lets it be asked, and the folder expected.
type DirRow = (
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    Option<Option<&'static str>>,
    PathBuf,
);

/// The override wins, then the config, then the home, then the launch
/// directory; a blank value is no answer, and the home is asked only when
/// nothing before it answers (`None` in the home column panics if asked).
#[test]
fn resolve_dir_follows_explicit_configured_home_relative() {
    let home = PathBuf::from("home");
    let cases: [DirRow; 5] = [
        (
            "explicit wins",
            Some(" over "),
            Some("conf"),
            None,
            PathBuf::from("over"),
        ),
        (
            "blank explicit",
            Some("  "),
            Some("conf"),
            None,
            PathBuf::from("conf"),
        ),
        (
            "blank configured",
            None,
            Some(" "),
            Some(Some("home")),
            home.join(DEALS_DIR),
        ),
        ("home", None, None, Some(Some("home")), home.join(DEALS_DIR)),
        (
            "no home",
            Some(""),
            None,
            Some(None),
            PathBuf::from(DEALS_DIR),
        ),
    ];
    for (row, explicit, configured, home, expected) in cases {
        let ask = || match home {
            Some(answer) => answer.map(PathBuf::from),
            None => panic!("{row}: the home is asked only as a fallback"),
        };
        assert_eq!(resolve_dir(explicit, configured, ask), expected, "{row}");
    }
}
