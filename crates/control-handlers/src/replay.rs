//! `replay.transport.set` and `replay.library.list`: the replay bar and the
//! replay folder, as named calls.
//!
//! Contract: the window lends a [`ReplayTransportPort`] for one call, as the
//! [`Replay`] family. The port hands out each
//! tab's [`ReplayTransport`], the sender the transport bar's clicks go
//! through, and names the folder the replay browser scans. What a call may
//! send, what it refuses and what it answers is decided here; the app only
//! sends. A dropped send is refused as retryable: the worker drains its queue
//! every few milliseconds, so a full one clears on its own.
//!
//! Rate class: a human or an agent rehearsing a session. Never per trade.

pub mod wire;
use quantick_engine::invariant::Invariant as _;
use std::path::{Path, PathBuf};

use quantick_control::wire::canonical_f32;
use quantick_control::{
    error::{ControlError, codes},
    registry::RegistryError,
    wire::{CanonicalDecimal, WireU64},
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{
    LAYOUT_PERMISSIONS, OBSERVE_PERMISSION_ID, READ, REPLAY_MODULE_ID, Spec, TRANSIENT,
};
pub use quantick_replay::clock::ReplayTransport;
use quantick_replay::clock::{MAX_SPEED, MIN_SPEED, ReplayControl};
use quantick_replay::library::{self, Library, MAX_DEPTH, MAX_FOLDER_NAMES, MAX_SCANNED_ENTRIES};
use quantick_replay::recording::RecordStatus;
use serde_json::json;

use self::wire::{
    DAY_FETCH_CAPABILITY_ID, DayFetchInput, DayFetchResult, LIBRARY_LIST_CAPABILITY_ID,
    LibraryListInput, LibraryListResult, LibraryProblem, LibrarySession, MAX_LISTED_PROBLEMS,
    MAX_LISTED_SESSIONS, RECORD_SET_CAPABILITY_ID, RecordOp, RecordSetInput, RecordSetResult,
    TRANSPORT_SET_CAPABILITY_ID, TransportAction, TransportSetInput, TransportSetResult,
};
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::{Family, Lend};
use crate::spec_text::spec_text;
use crate::tabs::{TabDirectory, tab_closed, tab_index};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::session::RATIO_DECIMAL_PLACES;
use quantick_operability::{Mapping, Source, UiBehaviour};

/// The details code of a transport call on a tab playing no recording.
pub const NOT_ACTIVE_CODE: &str = "replay.not_active";

/// The details code of a speed or fraction outside what the transport takes.
pub const OUT_OF_RANGE_CODE: &str = "out_of_range";

/// The details code of a command the tab's full queue did not take.
pub const BUSY_CODE: &str = "replay.transport_busy";

/// The details code of a recording asked of a tab that has no live market.
pub const RECORD_REFUSED_CODE: &str = "replay.record_refused";

/// The window's replay: each tab's transport, and the folder it plays from.
pub trait ReplayTransportPort {
    /// The transport of the tab at `index`; `None` when that tab is gone.
    fn replay_transport(&mut self, index: usize) -> Option<&mut dyn ReplayTransport>;
    /// The folder the replay browser reads, as the trader or the launch set it.
    fn replay_folder(&self) -> PathBuf;
    /// Start, stop or read the recording of the tab at `index`; `None` from a
    /// tab with no live market to record.
    fn replay_record(&mut self, index: usize, op: RecordOp) -> Option<RecordStatus>;
    /// The page's look-up, Download or Play, answering what it knows now.
    ///
    /// # Errors
    /// A turned-off plugin, a busy source, a Play over what the chart holds,
    /// and a day neither saved nor listed.
    fn replay_fetch(&mut self, ask: &DayFetchInput) -> Result<DayFetchResult, ControlError>;
}

/// The replay family: every call borrows the window's
/// [`ReplayTransportPort`] for its length.
pub struct Replay;

impl Family for Replay {
    type Lent<'a> = Box<dyn ReplayTransportPort + 'a>;
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: ReplayTransportPort + 'a> From<T> for Box<dyn ReplayTransportPort + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
}

/// The transport bar's `control` on the active tab as `replay.transport.set`,
/// run as the trader's hand. A seek is one call per gesture: the track sends
/// it on release, never per dragged frame.
#[must_use]
pub fn by_hand(control: ReplayControl) -> Invoke {
    let op = match control {
        ReplayControl::Play => TransportAction::Play,
        ReplayControl::Pause => TransportAction::Pause,
        ReplayControl::TogglePlay => TransportAction::Toggle,
        ReplayControl::Restart => TransportAction::Restart,
        ReplayControl::SetSpeed(x) => TransportAction::Speed { x: decimal(x) },
        ReplayControl::SeekToFraction(f) => TransportAction::SeekFraction { f: decimal(f) },
    };
    let input = TransportSetInput { tab_id: None, op };
    Invoke::new(CommandId::new(TRANSPORT_SET_CAPABILITY_ID), &input)
}

/// `replay.day.fetch`, run as the trader's hand.
#[must_use]
pub fn fetch_by_hand(input: &DayFetchInput) -> Invoke {
    Invoke::new(CommandId::new(DAY_FETCH_CAPABILITY_ID), input)
}

/// `replay.transport.set`: its speed bounds are the clock's own constants.
pub const TRANSPORT_SET: Spec = Spec {
    id: TRANSPORT_SET_CAPABILITY_ID,
    module: REPLAY_MODULE_ID,
    title: "Play, pause, speed up or seek a replay",
    description: spec_text!(
        Text(
            "Sends one command to a replaying tab's transport, as its bar's buttons, speed chips, seek track and Space do. `op.action` is `play`, `pause`, `toggle`, `restart`, `speed` with `x` from "
        ),
        Decimal(MIN_SPEED),
        Text(" to "),
        Decimal(MAX_SPEED),
        Text(
            ", or `seek_fraction` with `f` from 0 to 1; `x` and `f` are canonical decimal strings such as `\"2\"` or `\"0.5\"` (no trailing zeros), echoed as the transport took them. The worker takes it on its next tick, so the answer says it was queued; `session.replay` reads `playing`, `speed` and `progress` afterwards. A live tab is refused with details code `replay.not_active`, a speed or fraction out of range with `out_of_range`, and a full command queue with `replay.transport_busy`, which is retryable. Nothing changes on a refusal."
        ),
    ),
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Play, pause, speed and seek name the state they want, so a stale repeat lands where the first did; toggle flips whatever it finds. A seek rebuilds every bar of the chart from the new position, so a caller acting on a stale reading of the chart should read session.replay first.",
    ),
    posture: TRANSIENT,
    pagination: None,
};

/// `replay.library.list`: its bounds are the scan's and the listing's own constants.
pub const LIBRARY_LIST: Spec = Spec {
    id: LIBRARY_LIST_CAPABILITY_ID,
    module: REPLAY_MODULE_ID,
    title: "List the replay folder",
    description: spec_text!(
        Text(
            "Scans the folder the replay browser reads, as its Scan does, and lists every playable session (file relative to the folder, symbol, day, size) and everything that cannot be played, each with a stable code and advice. The scan looks into sub-folders up to "
        ),
        Count(MAX_DEPTH),
        Text(" deep and at no more than "),
        Count(MAX_SCANNED_ENTRIES),
        Text(" entries, each folder's names in reverse order (no more than "),
        Count(MAX_FOLDER_NAMES),
        Text(
            " per folder); a folder holding more sets `scan_truncated` and adds a `scan_truncated` problem. At most "
        ),
        Count(MAX_LISTED_SESSIONS),
        Text(" sessions and "),
        Count(MAX_LISTED_PROBLEMS),
        Text(
            " problems are listed; the counts and truncation flags say how many there are. Changes nothing."
        ),
    ),
    permissions: &[OBSERVE_PERMISSION_ID, "observe.replay"],
    stale_input_safety: None,
    posture: READ,
    pagination: None,
};

/// `replay.day.fetch`: the page's look-up, Download and Play.
pub const DAY_FETCH: Spec = Spec {
    id: DAY_FETCH_CAPABILITY_ID,
    module: REPLAY_MODULE_ID,
    title: "Look up, download or play a replay day",
    description: spec_text!(Text(
        "Without `day`, shows `provider`'s `symbol` on the replay page and looks its days up: call again while `busy`. A failed look-up is answered with `busy` false, and the next call asks anew. With `day`, runs the page's Download, or its Play with `play` (`paused` opens it paused): a saved day plays at once, its provider off or not, another downloads first; an empty `provider` plays a saved recording that names none. `status` says what the page says, a source's question included, which is answered on the page. Refused with details code `replay.source_busy` (retryable) while the source or a load runs, and `replay.refused` otherwise: a turned-off plugin, a day neither saved nor listed, or a Play over a position, order or armed strategy (a finished replay's simulated position does not count)."
    )),
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "A repeat while the day is coming is refused as busy, never downloaded twice; a later one downloads or plays the named day again.",
    ),
    posture: TRANSIENT,
    pagination: None,
};

/// `replay.record.set`.
pub const RECORD_SET: Spec = Spec {
    id: RECORD_SET_CAPABILITY_ID,
    module: REPLAY_MODULE_ID,
    title: "Record a market for replay",
    description: spec_text!(Text(
        "Records what a live tab's feed delivers, trades and order book, into the replay folder as `<provider>/<symbol>/recorded-YYYYMMDD.csv` and `.book` (UTC days). `op` is `start`, `stop` or `status`. Only live prints are kept, never backfilled history. The book is kept while the tab receives it (`book` says so); without it the day replays with no heatmap. Starting again the same day appends and marks the hole between. Reconnecting or reloading the tab's feed keeps it going, with the missed stretch marked as a hole; closing the tab, switching its market or opening a replay in it ends it. Play it with `replay.day.fetch` and `play`. A replaying tab is refused with details code `replay.record_refused`."
    )),
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Start and stop name the state they want: a repeat changes nothing, and it never overwrites a file.",
    ),
    posture: TRANSIENT,
    pagination: None,
};

/// Dock the replay calls.
///
/// # Errors
/// A capability already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Replay> + TabDirectory + ?Sized,
    A: JournalAccess,
{
    dock_call::<SetTransport, H, A>(registry)?;
    dock_call::<ListLibrary, H, A>(registry)?;
    dock_call::<SetRecord, H, A>(registry)?;
    dock_call::<FetchDay, H, A>(registry)
}

/// Look up, download or play, over [`DayFetchInput`].
pub struct FetchDay;

impl<H: Lend<Replay> + ?Sized> Call<H> for FetchDay {
    type Input = DayFetchInput;
    type Answer = DayFetchResult;

    const SPEC: CallSpec = CallSpec::untraced(DAY_FETCH);

    fn run<A: JournalAccess>(
        input: DayFetchInput,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<DayFetchResult, ControlError> {
        host.lend().replay_fetch(&input)
    }
}

/// Record a tab's market, over [`RecordSetInput`].
pub struct SetRecord;

impl<H: Lend<Replay> + TabDirectory + ?Sized> Call<H> for SetRecord {
    type Input = RecordSetInput;
    type Answer = RecordSetResult;

    const SPEC: CallSpec = CallSpec::untraced(RECORD_SET);

    fn run<A: JournalAccess>(
        input: RecordSetInput,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<RecordSetResult, ControlError> {
        let index = tab_index(host, input.tab_id)?;
        let tab_id = host.tab_id_at(index);
        let status = Lend::<Replay>::lend(host)
            .replay_record(index, input.op)
            .ok_or_else(|| record_refused(tab_id))?;
        Ok(RecordSetResult {
            tab_id: WireU64::new(tab_id),
            recording: status.recording,
            file: status.file.map(|file| file.display().to_string()),
            delivered: WireU64::new(status.delivered),
            trades: WireU64::new(status.trades),
            book_events: WireU64::new(status.book_events),
            holes: WireU64::new(status.holes),
            skipped: WireU64::new(status.skipped),
            book: status.book,
            error: status.error,
        })
    }
}

fn record_refused(tab_id: u64) -> ControlError {
    let mut refusal =
        ControlError::invalid_request(format!("tab {tab_id} has no live market to record"));
    refusal.context.details = Some(json!({ "code": RECORD_REFUSED_CODE }));
    refusal
}

/// Set the replay transport, over [`TransportSetInput`]: a local marker, since the wire
/// input's crate is not this one (the orphan rule; the marker keeps a `Call` move legal).
pub struct SetTransport;

impl<H: Lend<Replay> + TabDirectory + ?Sized> Call<H> for SetTransport {
    type Input = TransportSetInput;
    type Answer = TransportSetResult;

    /// Outside every replay's trace: the trace re-running a seek would fight
    /// the playback it is played back on.
    const SPEC: CallSpec = CallSpec::untraced(TRANSPORT_SET);

    fn run<A: JournalAccess>(
        input: TransportSetInput,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<TransportSetResult, ControlError> {
        let control = control(&input.op)?;
        let index = tab_index(host, input.tab_id)?;
        let tab_id = host.tab_id_at(index);
        let mut port = Lend::<Replay>::lend(host);
        let transport = port.replay_transport(index).ok_or_else(tab_closed)?;
        if !transport.is_replaying() {
            return Err(not_active(tab_id));
        }
        if !transport.send_control(control) {
            return Err(busy(tab_id));
        }
        Ok(TransportSetResult {
            tab_id: WireU64::new(tab_id),
            op: echo(control, input.op),
            queued: true,
        })
    }
}

/// List the replay library, over [`LibraryListInput`]: a local marker, since the wire
/// input's crate is not this one (the orphan rule; the marker keeps a `Call` move legal).
pub struct ListLibrary;

impl<H: Lend<Replay> + ?Sized> Call<H> for ListLibrary {
    type Input = LibraryListInput;
    type Answer = LibraryListResult;

    const SPEC: CallSpec = CallSpec::untraced(LIBRARY_LIST);

    fn run<A: JournalAccess>(
        _input: LibraryListInput,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<LibraryListResult, ControlError> {
        let folder = host.lend().replay_folder();
        Ok(listing(&library::scan(&folder)))
    }
}

/// The transport's own command for `action`, once its number is in range.
///
/// # Errors
/// A speed outside [`MIN_SPEED`]..=[`MAX_SPEED`] or a fraction outside
/// `0..=1`: the clock would clamp either, and a caller asking for 5000x must
/// hear it did not get it.
pub fn control(action: &TransportAction) -> Result<ReplayControl, ControlError> {
    Ok(match action {
        TransportAction::Play => ReplayControl::Play,
        TransportAction::Pause => ReplayControl::Pause,
        TransportAction::Toggle => ReplayControl::TogglePlay,
        TransportAction::Restart => ReplayControl::Restart,
        TransportAction::Speed { x } => {
            ReplayControl::SetSpeed(in_range("x", x, MIN_SPEED, MAX_SPEED)?)
        }
        TransportAction::SeekFraction { f } => {
            ReplayControl::SeekToFraction(in_range("f", f, 0.0, 1.0)?)
        }
    })
}

/// `asked`, its number replaced by the one `control` carries, written as
/// `session.replay` reads it back rather than the f32 widened to f64.
fn echo(control: ReplayControl, asked: TransportAction) -> TransportAction {
    match control {
        ReplayControl::SetSpeed(x) => TransportAction::Speed { x: decimal(x) },
        ReplayControl::SeekToFraction(f) => TransportAction::SeekFraction { f: decimal(f) },
        _ => asked,
    }
}

fn decimal(value: f32) -> CanonicalDecimal {
    canonical_f32(value, RATIO_DECIMAL_PLACES).invariant("a transport number is finite")
}

fn in_range(field: &str, text: &CanonicalDecimal, min: f32, max: f32) -> Result<f32, ControlError> {
    let value = text.as_str().parse::<f32>().unwrap_or(f32::INFINITY);
    if (min..=max).contains(&value) {
        return Ok(value);
    }
    let mut refusal = ControlError::invalid_request(format!(
        "`{field}` {} is outside {min}..={max}",
        text.as_str()
    ));
    refusal.context.details = Some(json!({
        "code": OUT_OF_RANGE_CODE, "field": field, "min": decimal(min), "max": decimal(max),
    }));
    Err(refusal)
}

fn not_active(tab_id: u64) -> ControlError {
    let mut refusal = ControlError::invalid_request(format!(
        "tab {tab_id} plays no recording; open one with the replay browser first"
    ));
    refusal.context.details = Some(json!({ "code": NOT_ACTIVE_CODE }));
    refusal
}

fn busy(tab_id: u64) -> ControlError {
    let mut refusal = ControlError::known(
        codes::CAPABILITY_UNAVAILABLE,
        format!("tab {tab_id}'s replay queue is full; nothing was sent, retry in a moment"),
        true,
    );
    refusal.context.details = Some(json!({ "code": BUSY_CODE }));
    refusal
}

/// `library` on the wire, each list bounded and counted.
#[must_use]
pub fn listing(library: &Library) -> LibraryListResult {
    let relative = |path: &Path| {
        let shown = path.strip_prefix(&library.root).unwrap_or(path);
        shown.to_string_lossy().replace('\\', "/")
    };
    let sessions = library.sessions.iter().take(MAX_LISTED_SESSIONS);
    let problems = library.problems.iter().take(MAX_LISTED_PROBLEMS);
    LibraryListResult {
        sessions: sessions
            .map(|entry| LibrarySession {
                file: relative(&entry.path),
                symbol: entry.symbol.clone(),
                date: entry.date.map(|date| date.label()),
                size_bytes: WireU64::new(entry.size_bytes),
            })
            .collect(),
        session_count: WireU64::new(library.sessions.len() as u64),
        sessions_truncated: library.sessions.len() > MAX_LISTED_SESSIONS,
        problems: problems
            .map(|problem| LibraryProblem {
                code: problem.kind.code().to_owned(),
                file: problem.path.as_deref().map(relative),
                fatal: problem.kind.is_fatal(),
                advice: problem.advice().to_owned(),
            })
            .collect(),
        problem_count: WireU64::new(library.problems.len() as u64),
        problems_truncated: library.problems.len() > MAX_LISTED_PROBLEMS,
        scan_truncated: library.is_truncated(),
    }
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "replay.record",
    title: "Start or stop recording the market on screen",
    keys: &[(Source::ToolbarAction, "Record")],
    mapping: Mapping::Capabilities(&[RECORD_SET_CAPABILITY_ID]),
}];

#[cfg(test)]
#[path = "replay_tests.rs"]
mod replay_tests;
