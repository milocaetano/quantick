//! `replay.transport.set` and `replay.library.list`: the replay bar and the
//! replay folder, as named calls.
//!
//! Contract: the window lends a [`ReplayTransportPort`] for one call, through
//! [`ReplayHost`], a blanket over its one
//! [`WorkspaceLender`](crate::lend::WorkspaceLender). The port hands out each
//! tab's [`ReplayTransport`], the sender the transport bar's clicks go
//! through, and names the folder the replay browser scans. What a call may
//! send, what it refuses and what it answers is decided here; the app only
//! sends. A dropped send is refused as retryable: the worker drains its queue
//! every few milliseconds, so a full one clears on its own.
//!
//! Rate class: a human or an agent rehearsing a session. Never per trade.

use std::path::{Path, PathBuf};

use quantick_control::{
    error::{ControlError, codes},
    id::ErrorCode,
    registry::RegistryError,
    wire::{CanonicalDecimal, WireU64},
};
use quantick_control_host::actions::ActionRegistry;
pub use quantick_replay::clock::ReplayTransport;
use quantick_replay::clock::{MAX_SPEED, MIN_SPEED, ReplayControl};
use quantick_replay::library::{self, Library};
use serde_json::json;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::WorkspaceLender;
use crate::tabs::{TabDirectory, tab_closed, tab_index};
use crate::wire::replay::{
    LIBRARY_LIST, LibraryListInput, LibraryListResult, LibraryProblem, LibrarySession,
    MAX_LISTED_PROBLEMS, MAX_LISTED_SESSIONS, TRANSPORT_SET, TransportAction, TransportSetInput,
    TransportSetResult,
};

/// The details code of a transport call on a tab playing no recording.
pub const NOT_ACTIVE_CODE: &str = "replay.not_active";

/// The details code of a speed or fraction outside what the transport takes.
pub const OUT_OF_RANGE_CODE: &str = "out_of_range";

/// The details code of a command the tab's full queue did not take.
pub const BUSY_CODE: &str = "replay.transport_busy";

/// The window's replay: each tab's transport, and the folder it plays from.
pub trait ReplayTransportPort {
    /// The transport of the tab at `index`; `None` when that tab is gone.
    fn replay_transport(&mut self, index: usize) -> Option<&mut dyn ReplayTransport>;
    /// The folder the replay browser reads, as the trader or the launch set it.
    fn replay_folder(&self) -> PathBuf;
}

/// The window lends its [`ReplayTransportPort`] for one call.
pub trait ReplayHost {
    fn replay(&mut self) -> Box<dyn ReplayTransportPort + '_>;
}

/// Every window that lends its calls lends its replay.
impl<H: WorkspaceLender + ?Sized> ReplayHost for H
where
    for<'a> H::Calls<'a>: Into<Box<dyn ReplayTransportPort + 'a>>,
{
    fn replay(&mut self) -> Box<dyn ReplayTransportPort + '_> {
        self.calls().into()
    }
}

/// Lent calls that are themselves the port convert as they are.
impl<'a, T: ReplayTransportPort + 'a> From<T> for Box<dyn ReplayTransportPort + 'a> {
    fn from(port: T) -> Self {
        Box::new(port)
    }
}

/// Dock both calls.
///
/// # Errors
/// A capability already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: ReplayHost + TabDirectory + ?Sized,
    A: JournalAccess,
{
    dock_call::<TransportSetInput, H, A>(registry)?;
    dock_call::<LibraryListInput, H, A>(registry)
}

impl<H: ReplayHost + TabDirectory + ?Sized> Call<H> for TransportSetInput {
    type Input = Self;
    type Answer = TransportSetResult;

    /// Outside every replay's trace: the trace re-running a seek would fight
    /// the playback it is played back on.
    const SPEC: CallSpec = CallSpec::untraced(TRANSPORT_SET);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<TransportSetResult, ControlError> {
        let control = control(&input.op)?;
        let index = tab_index(host, input.tab_id)?;
        let tab_id = host.tab_id_at(index);
        let mut port = host.replay();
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

impl<H: ReplayHost + ?Sized> Call<H> for LibraryListInput {
    type Input = Self;
    type Answer = LibraryListResult;

    const SPEC: CallSpec = CallSpec::untraced(LIBRARY_LIST);

    fn run<A: JournalAccess>(
        _input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<LibraryListResult, ControlError> {
        let folder = host.replay().replay_folder();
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

/// `asked`, its number replaced by the one `control` carries, so the answer
/// states what the transport took rather than the f32 widened to f64.
fn echo(control: ReplayControl, asked: TransportAction) -> TransportAction {
    match control {
        ReplayControl::SetSpeed(x) => TransportAction::Speed { x: decimal(x) },
        ReplayControl::SeekToFraction(f) => TransportAction::SeekFraction { f: decimal(f) },
        _ => asked,
    }
}

/// `value` as its shortest decimal; `+ 0.0` folds the `-0` a negative
/// underflow parses to, which no canonical decimal spells.
fn decimal(value: f32) -> CanonicalDecimal {
    CanonicalDecimal::new((value + 0.0).to_string())
        .expect("a finite f32 displays as a canonical decimal")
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
    let mut refusal = ControlError::new(
        ErrorCode::new(codes::CAPABILITY_UNAVAILABLE)
            .expect("the control error code is registered"),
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

#[cfg(test)]
#[path = "replay_tests.rs"]
mod replay_tests;
