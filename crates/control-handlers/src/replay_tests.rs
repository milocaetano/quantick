//! The replay calls through a fake window: every transport action reaches
//! the replaying tab as its own command, every refusal sends nothing, and the
//! folder listing is relative, coded and bounded.

use crate::replay::wire::RecordOp;
use quantick_control::envelope::ActorContext;
use quantick_replay::recording::RecordStatus;
use serde_json::{Value, json};

use super::wire::{DayFetchInput, DayFetchResult};
use super::*;
use crate::lend::WorkspaceLender;
use crate::scratch::ScratchDir;
use crate::test_support::{FakeAccess, FakeWindow};

/// One tab: whether it replays, whether its queue takes a command, and
/// what it was sent.
#[derive(Default)]
struct FakeTab {
    replaying: bool,
    full: bool,
    sent: Vec<ReplayControl>,
}

impl ReplayTransport for FakeTab {
    fn is_replaying(&self) -> bool {
        self.replaying
    }
    fn send_control(&mut self, control: ReplayControl) -> bool {
        if self.full {
            return false;
        }
        self.sent.push(control);
        true
    }
}

/// Two tabs, ids 10 and 20, the first on screen; the folder the browser reads.
struct Window {
    tabs: Vec<FakeTab>,
    folder: PathBuf,
}

impl Window {
    /// The first tab replaying, the second live.
    fn new() -> Self {
        let replaying = FakeTab {
            replaying: true,
            ..FakeTab::default()
        };
        Self {
            tabs: vec![replaying, FakeTab::default()],
            folder: PathBuf::from("no-such-replay-folder"),
        }
    }
    fn sent(&self, index: usize) -> &[ReplayControl] {
        &self.tabs[index].sent
    }
}

impl WorkspaceLender for Window {
    type Calls<'a> = &'a mut Self;
    fn calls(&mut self) -> &mut Self {
        self
    }
}

impl ReplayTransportPort for &mut Window {
    fn replay_transport(&mut self, index: usize) -> Option<&mut dyn ReplayTransport> {
        Some(self.tabs.get_mut(index)?)
    }
    fn replay_folder(&self) -> PathBuf {
        self.folder.clone()
    }
    fn replay_record(&mut self, _: usize, _: RecordOp) -> Option<RecordStatus> {
        None
    }
    fn replay_fetch(&mut self, _: &DayFetchInput) -> Result<DayFetchResult, ControlError> {
        Err(ControlError::invalid_request("no replay page here"))
    }
}

crate::test_support::fake_tab_directory!(Window, |_host| [10, 20]);

fn run<C: Call<Window>>(window: &mut Window, input: Value) -> Result<Value, ControlError> {
    let actor: ActorContext = FakeWindow::assistant();
    let mut access = FakeAccess::default();
    let answer =
        crate::call::handler::<C, Window, FakeAccess>()(window, &mut access, &actor, &input);
    assert!(access.events.is_empty(), "neither call journals");
    answer
}

fn transport(window: &mut Window, input: Value) -> Result<Value, ControlError> {
    run::<SetTransport>(window, input)
}

fn code(error: &ControlError) -> &str {
    error.context.details.as_ref().unwrap()["code"]
        .as_str()
        .unwrap()
}

#[test]
fn every_transport_action_reaches_the_replaying_tab() {
    let rows = [
        (json!({"action": "play"}), ReplayControl::Play, None),
        (json!({"action": "pause"}), ReplayControl::Pause, None),
        (json!({"action": "toggle"}), ReplayControl::TogglePlay, None),
        (json!({"action": "restart"}), ReplayControl::Restart, None),
        (
            json!({"action": "speed", "x": "10"}),
            ReplayControl::SetSpeed(10.0),
            None,
        ),
        (
            json!({"action": "speed", "x": "0.1"}),
            ReplayControl::SetSpeed(MIN_SPEED),
            None,
        ),
        (
            json!({"action": "speed", "x": "1000"}),
            ReplayControl::SetSpeed(MAX_SPEED),
            None,
        ),
        (
            json!({"action": "speed", "x": "2.33333333333"}),
            ReplayControl::SetSpeed(2.333_333_3),
            Some(json!({"action": "speed", "x": "2.333333"})),
        ),
        (
            json!({"action": "seek_fraction", "f": "0"}),
            ReplayControl::SeekToFraction(0.0),
            None,
        ),
        (
            json!({"action": "seek_fraction", "f": "0.1"}),
            ReplayControl::SeekToFraction(0.1),
            None,
        ),
        (
            json!({"action": "seek_fraction", "f": "1"}),
            ReplayControl::SeekToFraction(1.0),
            None,
        ),
    ];
    for (op, expected, rounded) in rows {
        let mut window = Window::new();
        let answer = transport(&mut window, json!({"op": op}))
            .unwrap_or_else(|error| panic!("{op}: {error:?}"));
        assert_eq!(window.sent(0), [expected], "{op}");
        assert_eq!(answer["tab_id"], "10", "{op}: the tab on screen");
        let echo = rounded.unwrap_or_else(|| op.clone());
        assert_eq!(answer["op"], echo, "{op}: the number the transport took");
        assert_eq!(answer["queued"], true, "{op}");
    }
}

/// What the transport bar sends by hand reaches the tab on screen as the
/// very control the bar asked for.
#[test]
fn each_bar_control_by_hand_reaches_the_tab_on_screen_unchanged() {
    let rows = [
        ReplayControl::Play,
        ReplayControl::Pause,
        ReplayControl::TogglePlay,
        ReplayControl::Restart,
        ReplayControl::SetSpeed(0.5),
        ReplayControl::SetSpeed(MAX_SPEED),
        ReplayControl::SeekToFraction(0.0),
        ReplayControl::SeekToFraction(0.375),
        ReplayControl::SeekToFraction(1.0),
    ];
    for control in rows {
        let mut window = Window::new();
        let call = by_hand(control);
        assert_eq!(call.id, TRANSPORT_SET_CAPABILITY_ID, "{control:?}");
        transport(&mut window, call.input).unwrap_or_else(|error| panic!("{control:?}: {error:?}"));
        assert_eq!(window.sent(0), [control], "{control:?}");
    }
}

#[test]
fn a_named_tab_is_the_one_driven() {
    let mut window = Window::new();
    window.tabs.swap(0, 1);
    let answer = transport(
        &mut window,
        json!({"tab_id": "20", "op": {"action": "play"}}),
    )
    .expect("the second tab replays");
    assert_eq!(answer["tab_id"], "20");
    assert_eq!(window.sent(1), [ReplayControl::Play]);
    assert!(
        window.sent(0).is_empty(),
        "the tab on screen was not touched"
    );
}

#[test]
fn speeds_and_fractions_out_of_range_are_refused_and_send_nothing() {
    let rows = [
        (json!({"action": "speed", "x": "0"}), "0.1", "1000"),
        (json!({"action": "speed", "x": "0.09"}), "0.1", "1000"),
        (json!({"action": "speed", "x": "-2"}), "0.1", "1000"),
        (json!({"action": "speed", "x": "1000.5"}), "0.1", "1000"),
        (json!({"action": "seek_fraction", "f": "-0.01"}), "0", "1"),
        (json!({"action": "seek_fraction", "f": "1.01"}), "0", "1"),
    ];
    for (op, min, max) in rows {
        let mut window = Window::new();
        let error = transport(&mut window, json!({"op": op})).expect_err(&op.to_string());
        assert_eq!(error.code.as_str(), codes::INVALID_REQUEST, "{op}");
        assert_eq!(code(&error), OUT_OF_RANGE_CODE, "{op}");
        let details = error.context.details.as_ref().unwrap();
        assert_eq!(details["min"], min, "{op}: the bound as a decimal string");
        assert_eq!(details["max"], max, "{op}: the bound as a decimal string");
        assert!(window.sent(0).is_empty(), "{op}: nothing was sent");
    }
}

#[test]
fn a_live_tab_is_refused_as_not_replaying() {
    let mut window = Window::new();
    let error = transport(
        &mut window,
        json!({"tab_id": "20", "op": {"action": "play"}}),
    )
    .expect_err("the second tab is live");
    assert_eq!(code(&error), NOT_ACTIVE_CODE);
    assert!(!error.retryable, "a retry finds the tab as live as before");
    assert!(window.sent(1).is_empty());
}

#[test]
fn a_full_queue_is_refused_as_retryable() {
    let mut window = Window::new();
    window.tabs[0].full = true;
    let error =
        transport(&mut window, json!({"op": {"action": "pause"}})).expect_err("the queue is full");
    assert_eq!(error.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
    assert_eq!(code(&error), BUSY_CODE);
    assert!(error.retryable, "the worker drains the queue on its own");
}

#[test]
fn an_unknown_tab_or_action_is_refused() {
    let mut window = Window::new();
    let unknown_tab = json!({"tab_id": "99", "op": {"action": "play"}});
    assert!(transport(&mut window, unknown_tab).is_err());
    let unknown_action = json!({"op": {"action": "rewind"}});
    assert!(transport(&mut window, unknown_action).is_err());
    let number = json!({"op": {"action": "speed", "x": 0.5}});
    assert!(
        transport(&mut window, number).is_err(),
        "a speed is a decimal string, never a float"
    );
    assert!(window.sent(0).is_empty());
}

const SESSION: &str = "\
# quantick-replay 1
# symbol=WINJ26
# timezone=-03:00
Date,Time,Price,Bid,Ask,Volume,Side
2026-03-16,10:00:00.000,182035,182030,182035,12,B
";

#[test]
fn the_library_lists_sessions_relative_to_the_folder_with_coded_problems() {
    let scratch = ScratchDir::new("replay-library-list");
    scratch.write("WINJ26/20260316.csv", SESSION);
    scratch.write("notes.txt", "not a session");
    let mut window = Window::new();
    window.folder = scratch.path().to_path_buf();
    let listed = run::<ListLibrary>(&mut window, json!({})).expect("a read");
    assert_eq!(
        listed["sessions"],
        json!([{"file": "WINJ26/20260316.csv", "symbol": "WINJ26", "date": "2026-03-16", "size_bytes": SESSION.len().to_string()}])
    );
    assert_eq!(listed["problems"][0]["code"], "not_a_session_file");
    assert_eq!(listed["problems"][0]["file"], "notes.txt");
    assert_eq!(listed["problems"][0]["fatal"], false);
    assert_eq!(listed["sessions_truncated"], false);
    assert_eq!(listed["scan_truncated"], false);
}

#[test]
fn a_missing_folder_is_one_fatal_problem() {
    let mut window = Window::new();
    let listed = run::<ListLibrary>(&mut window, json!({})).expect("a read");
    assert_eq!(listed["sessions"], json!([]));
    assert_eq!(listed["problems"][0]["code"], "folder_missing");
    assert_eq!(listed["problems"][0]["fatal"], true);
    assert!(
        listed["problems"][0].get("file").is_none(),
        "the folder is no file"
    );
}

#[test]
fn the_library_listing_is_bounded_and_counts_the_rest() {
    let scratch = ScratchDir::new("replay-library-bounds");
    for day in 0..=MAX_LISTED_SESSIONS {
        scratch.write(format!("WINJ26/session{day}.csv"), SESSION);
    }
    for file in 0..=MAX_LISTED_PROBLEMS {
        scratch.write(format!("note{file}.txt"), "");
    }
    let listed = listing(&library::scan(scratch.path()));
    assert_eq!(listed.sessions.len(), MAX_LISTED_SESSIONS);
    assert_eq!(listed.session_count.get(), MAX_LISTED_SESSIONS as u64 + 1);
    assert!(listed.sessions_truncated);
    assert_eq!(listed.problems.len(), MAX_LISTED_PROBLEMS);
    assert_eq!(listed.problem_count.get(), MAX_LISTED_PROBLEMS as u64 + 1);
    assert!(listed.problems_truncated);
}

#[test]
fn a_scan_cut_short_is_flagged() {
    let scratch = ScratchDir::new("replay-library-scan-cap");
    scratch.write("WINJ26/20260316.csv", SESSION);
    scratch.write("WINJ26/20260317.csv", SESSION);
    let listed = listing(&library::scan_within(scratch.path(), 2));
    assert!(listed.scan_truncated);
}
