//! The first action — a human mark: "look at this" turned into a referent a
//! client can quote back.
//!
//! Plan §2.2 and `CLAUDE.md`'s *Operable without a hand*: a capability a trader does
//! exists as a named call with an actor in its signature, not only inside a
//! click handler. The UI hotkey, the `QUANTICK_CONTROL_MARK` hook, a
//! deterministic test and an authorized agent all arrive at the same handler
//! through the action registry. The gateway keeps the action unavailable to
//! remote observer clients: its permissions are not in the observer ceiling,
//! so a remote invocation is refused before dispatch.
//!
//! The one thing the mark reads is what is under the pointer on the tab the
//! trader is looking at, through [`MarkTab`]; the resolved target, the note
//! and the journal line are decided here.

pub use quantick_control_wire::attention::*;

use crate::call::{Call, CallCx, CallSpec, Resolved, dock_resolved};
use quantick_control::{
    envelope::ActorKind,
    error::ControlError,
    limits::CONTROL_REASON_MAX_BYTES,
    registry::{EffectPersistence, IdempotencyPolicy, RegistryError},
    wire::WireU64,
};
use quantick_control_host::authority::{DURABLE, Posture, Spec};
use quantick_control_host::journal::{EventActor, NewEvent};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::interaction::CursorSnapshot;
use quantick_stores::config::AppConfig;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{JournalAccess, OpenTabs};
use quantick_control_host::actions::ActionRegistry;

/// The annotate tier's identifiers this action docks into (contract §7).
pub use quantick_control_host::authority::{
    ANNOTATE_ATTENTION_PERMISSION_ID, ANNOTATE_EFFECT_ID, ANNOTATE_PERMISSION_ID,
    ANNOTATOR_PROFILE_ID, ATTENTION_MODULE_ID, CAPABILITY_VERSION, NO_CONFIRMATION_ID,
    UI_BOUNDED_COST_ID,
};

/// One open tab as a mark reads it: what is under the pointer now. The
/// window lends its tabs through [`OpenTabs`].
pub trait MarkTab {
    /// The fully resolved cursor target — pane, bar, price, flow cell,
    /// drawing — at this instant, on the tab with `tab_id`.
    fn cursor_snapshot(&self, tab_id: u64, config: &AppConfig) -> CursorSnapshot;
}

/// What is under the pointer on the tab the trader is looking at.
fn active_cursor<P: OpenTabs<Tab: MarkTab> + ?Sized>(
    app: &P,
) -> Result<CursorSnapshot, ControlError> {
    let index = app.active_tab_index();
    let tab = app.open_tab(index).ok_or_else(crate::tabs::tab_closed)?;
    Ok(tab.cursor_snapshot(app.tab_id_at(index), app.config()))
}

/// What a mark takes: an optional note the human typed, and optionally the
/// target itself. The hotkey resolves the pointer and supplies the target, so
/// the input alone determines the mark and a control trace can replay it
/// identically; a caller that supplies none gets what is under the pointer
/// at that moment — and a replayed entry without one is refused rather than
/// resolved against the rerun's pointer, which is not the one that was
/// marked.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarkInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = CONTROL_REASON_MAX_BYTES))]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<CursorSnapshot>,
}

/// A mark after resolution: the target is settled, and the input says how it
/// was settled. This is what the control trace records and what a replay
/// hands back, so a rerun marks the bar that was marked rather than whatever
/// the pointer happens to be over.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarkCanonicalInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = CONTROL_REASON_MAX_BYTES))]
    pub note: Option<String>,
    pub target: CursorSnapshot,
    pub target_source: MarkTargetSource,
}

/// Who settled a mark's target.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MarkTargetSource {
    /// The pointer of this window, read when the mark was taken.
    Pointer,
    /// The caller passed the target it had read from a snapshot.
    Supplied,
    /// A control trace re-injected a recorded mark.
    Replayed,
}

impl MarkTargetSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pointer => "pointer",
            Self::Supplied => "supplied",
            Self::Replayed => "replayed",
        }
    }
}

/// What a mark returns: where it landed in the journal and exactly what was
/// pointed at when it was taken. The journal event at `sequence` carries the
/// wall-clock time; the result does not repeat it, so the trace's result
/// digest depends on what was marked and on its place in the journal, never
/// on the clock.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MarkResult {
    pub sequence: WireU64,
    pub target: CursorSnapshot,
    /// Who resolved the target: `pointer` — the human's pointer, at the
    /// gesture (the hotkey and the hook pass it) or at the call (a caller
    /// that passed none); `supplied` — an agent passed a target it read from
    /// a snapshot; `replayed` — a control trace re-injected a recorded mark.
    pub target_source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub actor: EventActor,
}

/// The mark's spec, as the registry publishes it. A mark adds to an
/// append-only journal; stale input cannot damage existing state, which is
/// why no expected revision is demanded.
pub const MARK: Spec = Spec {
    id: MARK_CAPABILITY_ID,
    module: ATTENTION_MODULE_ID,
    title: "Mark what is under the pointer",
    description: "Appends a journal event carrying the fully resolved cursor target — pane, bar, price, flow cell, drawing — plus an optional note, attributed to its actor. The primitive that turns \"look at this\" into a referent a client can quote back.",
    permissions: &[ANNOTATE_PERMISSION_ID, ANNOTATE_ATTENTION_PERMISSION_ID],
    stale_input_safety: Some(
        "A mark appends one journal event and overwrites nothing; a stale caller can only mark the wrong thing, which the event's resolved target makes visible.",
    ),
    posture: Posture {
        effect: ANNOTATE_EFFECT_ID,
        idempotency: IdempotencyPolicy::Forbidden,
        persistence: EffectPersistence::Transient,
        reversible: false,
        ..DURABLE
    },
    pagination: None,
};
/// `attention.mark.create`, over [`MarkCanonicalInput`]: what is under the
/// pointer *now* becomes part of the input, so the trace line and a replay
/// of it name the same bar. One path for the hotkey, the hook, the tests, a
/// replayed trace entry and any authorized agent.
pub struct CreateMark;

/// The mark the trader's own hand takes: `note`, on what is under the pointer.
#[must_use]
pub fn by_hand(note: Option<String>) -> Invoke {
    let input = MarkInput { note, target: None };
    Invoke::new(CommandId::new(MARK_CAPABILITY_ID), &input)
}

impl<P: OpenTabs<Tab: MarkTab> + ?Sized> Resolved<P> for CreateMark {
    type Asked = MarkInput;

    fn resolve(input: MarkInput, app: &P) -> Result<MarkCanonicalInput, ControlError> {
        let (target, target_source) = match input.target {
            Some(target) => (target, MarkTargetSource::Supplied),
            None => (active_cursor(app)?, MarkTargetSource::Pointer),
        };
        Ok(MarkCanonicalInput {
            note: input.note,
            target,
            target_source,
        })
    }
}

impl<P: ?Sized> Call<P> for CreateMark {
    type Input = MarkCanonicalInput;
    type Answer = MarkResult;
    /// The mark journals its own event: the answer quotes its sequence.
    const SPEC: CallSpec = CallSpec::traced(MARK);

    fn run<A: JournalAccess>(
        input: MarkCanonicalInput,
        _app: &mut P,
        cx: &mut CallCx<'_, A>,
    ) -> Result<MarkResult, ControlError> {
        if input
            .note
            .as_ref()
            .is_some_and(|note| note.len() > CONTROL_REASON_MAX_BYTES)
        {
            return Err(ControlError::invalid_request(format!(
                "a mark note is at most {CONTROL_REASON_MAX_BYTES} bytes"
            )));
        }
        let target = input.target;
        // A rerun says how *this* mark arrived: from the trace, not from a
        // pointer that was somewhere else. What the original run resolved stays
        // in the trace line.
        let target_source = if cx.actor.actor_kind == ActorKind::Automation {
            MarkTargetSource::Replayed
        } else {
            input.target_source
        }
        .as_str();
        let event_actor = EventActor::from(cx.actor);
        let payload = json!({
            "target": target,
            "target_source": target_source,
            "note": input.note,
            "actor": event_actor,
        });
        let event = NewEvent::by(ATTENTION_MODULE_ID, MARK_EVENT_KIND, cx.actor, payload);
        Ok(MarkResult {
            sequence: cx.access.record_event(event),
            target,
            target_source: target_source.to_owned(),
            note: input.note,
            actor: event_actor,
        })
    }
}

/// Dock the mark: resolved against the pointer at call time, recorded in
/// the control trace with its target settled.
///
/// # Errors
/// A capability already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: OpenTabs<Tab: MarkTab> + ?Sized,
    A: JournalAccess,
{
    dock_resolved::<CreateMark, H, A>(registry)
}

use quantick_operability::{Mapping, Source, UiBehaviour};
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "attention.mark.create",
    title: "Take a mark of what is under the pointer",
    reach: "Ctrl+M",
    keys: &[(Source::Hotkey, "MARK_SHORTCUT")],
    mapping: Mapping::Capabilities(&["attention.mark.create"]),
}];

#[cfg(test)]
#[path = "attention_tests.rs"]
mod attention_tests;
