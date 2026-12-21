//! The REC control on the wire: the recorder's view as the control plane
//! reports it, and the refusals its act answers with.
//!
//! The view is the same [`RecordingView`] every chrome surface draws, so the
//! words here are the chrome's words. `feed.deal_recording.set` reaches the
//! tab's recorder through the desk's
//! [`DealRecordingPort::deal_recorder`](crate::deal_recorder::DealRecordingPort::deal_recorder),
//! the owner the REC button acts on; what it refuses and says back is decided
//! here.
//!
//! Rate class: a human or an agent asking about, or flipping, the recorder.
//! Never per trade.

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use quantick_control::{
    error::{ControlError, codes},
    id::ErrorCode,
    registry::RegistryError,
    wire::WireU64,
};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::deal_recording::{
    DealRecordingInput, DealRecordingResult, DealRecordingSnapshot, RecordedDaySnapshot, SET,
};
use quantick_control_wire::held::Invariant as _;
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_replay::recorder::{DealRecordingAction, DealRecordingError, RecState, RecordingView};

use crate::deal_recorder::DealRefusal;
use crate::desk::{Desk, unavailable};
use crate::lend::Lend;
use crate::tabs::{TabDirectory, tab_closed, tab_index};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::settings_sections::SettingsAct;

/// Dock `feed.deal_recording.set`.
///
/// # Errors
/// A capability already docked.
pub fn register<H: Lend<Desk> + TabDirectory + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<DealRecordingInput, H, A>(registry)
}

impl<H: Lend<Desk> + TabDirectory + ?Sized> Call<H> for DealRecordingInput {
    type Input = Self;
    type Answer = DealRecordingResult;
    const SPEC: CallSpec = CallSpec::traced(SET);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<DealRecordingResult, ControlError> {
        set(host, cx.actor.requested_at_unix_ms, input)
    }
}

fn set<H: Lend<Desk> + TabDirectory + ?Sized>(
    host: &mut H,
    requested_at_unix_ms: i64,
    input: DealRecordingInput,
) -> Result<DealRecordingResult, ControlError> {
    let index = tab_index(host, input.tab_id)?;
    let tab_id = host.tab_id_at(index);
    let mut desk = host.lend().ok_or_else(unavailable)?;
    let tab = desk.deal_recorder(index).ok_or_else(tab_closed)?;
    if tab.replaying() {
        return Err(replaying(tab_id));
    }
    // Resolve every data-dependent refusal before changing the durable
    // default. A call is atomic with respect to that setting: bad day, replay,
    // or unsupported start leaves the workspace untouched.
    let day = input
        .load_day
        .as_deref()
        .map(|day| recorded_day(tab.recorder_view().as_ref(), day, tab.recorded_symbol()))
        .transpose()?;
    let acts = match (day, input.enabled) {
        (Some(day), Some(true)) => [Some(DealRecordingAction::LoadDayAndStart(day)), None],
        (day, enabled) => [
            day.map(DealRecordingAction::LoadDay),
            enabled.map(|on| {
                if on {
                    DealRecordingAction::Start
                } else {
                    DealRecordingAction::Stop
                }
            }),
        ],
    };
    for action in acts.into_iter().flatten() {
        (tab.act_on_recorder(action, requested_at_unix_ms)).map_err(recording_error)?;
    }
    if let Some(on) = input.record_by_default {
        desk.settle(SettingsAct::RecordDeals(on))?;
    }
    let tab = desk.deal_recorder(index).ok_or_else(tab_closed)?;
    Ok(DealRecordingResult {
        tab_id: WireU64::new(tab_id),
        symbol: tab.recorded_symbol().to_owned(),
        recording: tab.recorder_view().as_ref().map(snapshot),
    })
}

/// The call that runs `action` as the trader's hand on `tab_id`, or the
/// action back when no call carries it (a day by index, the trades view, the folder).
///
/// # Errors
/// The action itself, for the caller to hand to the owner.
pub fn by_hand(tab_id: u64, action: DealRecordingAction) -> Result<Invoke, DealRecordingAction> {
    let enabled = match action {
        DealRecordingAction::Start => true,
        DealRecordingAction::Stop => false,
        other => return Err(other),
    };
    let input = DealRecordingInput {
        tab_id: Some(WireU64::new(tab_id)),
        enabled: Some(enabled),
        load_day: None,
        record_by_default: None,
    };
    Ok(Invoke::new(CommandId::new(SET.id), &input))
}

/// The view, on the wire.
pub fn snapshot(view: &RecordingView) -> DealRecordingSnapshot {
    DealRecordingSnapshot {
        state: match view.state {
            RecState::Unsupported => "unsupported",
            RecState::Off => "off",
            RecState::Recording => "recording",
            RecState::Stale => "stale",
            RecState::Recorded => "recorded",
        }
        .to_owned(),
        since_unix_ms: view.since_ms,
        first_reading_unix_ms: view.first_reading_ms,
        session_deals: view.reading.map(WireU64::new),
        file: view.path.as_ref().map(|path| path.display().to_string()),
        samples_written: WireU64::new(view.written),
        deal_count_available: view.deal_count_available(),
        recorded_days: view
            .days
            .iter()
            .map(|day| RecordedDaySnapshot {
                day: day.day.clone(),
                first_unix_ms: day.first.time_ms,
                last_unix_ms: day.last.time_ms,
                session_deals: WireU64::new(day.last.session_deals),
                samples: WireU64::new(day.samples),
                from_open: day.started_at_open(),
            })
            .collect(),
        loaded_days: view.loaded_days.clone(),
        error: view.error.clone(),
        record_by_default: view.default_on,
        counter_stale: view.counter_stale,
    }
}

/// A replay is another tape: the live market's recorder is not reachable
/// over it, and the answer says so rather than reading as "no counter".
pub fn replaying(tab_id: u64) -> ControlError {
    ControlError::invalid_request(format!(
        "tab {} is replaying; the live market's deal recorder is reachable again when the \
         replay closes",
        tab_id
    ))
}

/// Which of the recorder's days `day` names, by index into
/// [`RecordingView::days`]; `view` is `None` on a feed with no counter and
/// nothing loaded. Either way an unknown day is refused before anything
/// changes, so the call stays atomic.
pub fn recorded_day(
    view: Option<&RecordingView>,
    day: &str,
    symbol: &str,
) -> Result<usize, ControlError> {
    let unknown = || {
        ControlError::invalid_request(format!(
            "no recorded day '{day}' for {symbol}; feed.status lists the recorded days"
        ))
    };
    view.ok_or_else(unknown)?
        .days
        .iter()
        .position(|recorded| recorded.day == day)
        .ok_or_else(unknown)
}

/// A recorder or selector refusal, on the wire. Only storage can succeed on
/// a retry.
pub fn recording_error(error: DealRefusal) -> ControlError {
    let retryable = matches!(error, DealRefusal::Recorder(DealRecordingError::Storage(_)));
    ControlError::new(
        ErrorCode::new(codes::CAPABILITY_UNAVAILABLE)
            .invariant("the control error code is registered"),
        error.to_string(),
        retryable,
    )
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "feed.deal_recording.set",
    title: "Record the venue's deal counter, stop, load a recorded day, or show the pane as \
                trades bars",
    reach: "the REC control beside the symbol and its popover; the Settings window's \
                `Record deals by default` row",
    // The call's `record_by_default` is the same choice as the Settings row.
    keys: &[
        (Source::ToolbarAction, "DealRecording"),
        (Source::MenuEntry, "Record deals by default"),
    ],
    // `ShowAsTrades` is the popover's shortcut to the `trades` rule, the
    // same recut `layout.pane.set_bar_spec` drives; `OpenFolder` reveals
    // the recording directory in the OS file browser, a hand-only
    // convenience whose path `feed.status` reports as `file`.
    mapping: Mapping::Capabilities(&["feed.deal_recording.set", "layout.pane.set_bar_spec"]),
}];

#[cfg(test)]
#[path = "deal_recording_tests.rs"]
mod deal_recording_tests;
