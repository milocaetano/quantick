//! The in-process action door's use-case pipeline: everything an action
//! invoked from inside the application decides before and after its handler
//! runs — the hotkey, a launch hook, a test, a replayed trace entry, or an
//! authorized remote client handed through the window.
//!
//! Contract: [`prepare`] refuses a call without a process identity, an
//! unknown capability, and a replay of an action no trace may hold; picks the
//! actor per [`ActionOrigin`]; validates the input (a replay against the
//! resolved shape it was recorded in, anything else against the caller's
//! schema, then resolves it and checks it can be recorded); and appends the
//! intent to the replay's control trace before anything happens (contract
//! §11). The caller runs the handler with the [`Prepared`] actor and input.
//! [`finish`] validates the result, appends the result line and lets the
//! recording's walk learn the action. Refusals and a failed result line are
//! returned, never logged: the window owns the log.
//!
//! [`UiActor::mint`] is the window's own actor, and [`read_envelope`] the
//! envelope an in-process read goes through the observer contract with.
//!
//! Owner: the window supplies its process identity as the `local_actor`
//! closure, the clock as a value and the active tab's replay as a value; this
//! file reads no clock and opens nothing but the trace sidecar.
//!
//! Rate class: per request. An action is a human gesture; opening the trace
//! sidecar is rare and off the frame path.

use crate::ids::Invariant as _;
use std::path::PathBuf;
use std::sync::Arc;

use quantick_control::{
    envelope::{ActorContext, ActorKind, RequestEnvelope},
    error::{ControlError, codes},
    handshake::CURRENT_PROTOCOL_VERSION,
    id::{CapabilityId, ConnectionId, ErrorCode, InstanceId, PrincipalId, RequestId},
    wire::WireU64,
};
use quantick_control_host::{
    actions::{ActionRegistry, RegisteredAction},
    admission::known_error,
    trace::{
        ControlTrace, NoTrace, ReplayTraceFile, TRACE_VERSION, TraceEntry, TraceError,
        result_digest,
    },
};
use serde_json::Value;

use quantick_control_wire::trace_replay::TraceWalks;

/// What the journal records as the author of a human action taken in the
/// window. Self-declared like every client name, and honest.
pub const UI_ACTOR_CLIENT_NAME: &str = "quantick-ui";

/// The reason a replayed call's actor carries.
pub const REPLAYED_REASON: &str = "replayed from the control trace";

/// Where an action came from: the human at this window, whose action during a
/// replay is recorded in the control trace; the control trace itself replaying
/// that action, which must not be recorded again; or an authorized client on
/// the local gateway, carrying the actor the *connection* proved — never one
/// the payload claimed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ActionOrigin {
    Human,
    /// The trace speaking, carrying the operator the recorded run attributed
    /// the action to. Automation is what *acts* now — that is what a mark
    /// reports as its target source — but what the action produces belongs to
    /// whoever produced it the first time, or to nobody when that was the
    /// trader's own hand. A rerun that stamped every object "automation"
    /// would not be the session it claims to reproduce.
    TraceReplay(Box<RecordedActor>),
    Remote(Box<ActorContext>),
    /// A launch hook acting as an agent, which no replay's trace records.
    LaunchHook(Box<ActorContext>),
}

/// Who a recorded action belonged to, as its trace line says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordedActor {
    pub actor_kind: ActorKind,
    pub client_name: String,
}

impl ActionOrigin {
    #[must_use]
    pub fn actor_kind(&self) -> ActorKind {
        match self {
            Self::Human => ActorKind::HumanUi,
            Self::TraceReplay(_) => ActorKind::Automation,
            Self::Remote(actor) | Self::LaunchHook(actor) => actor.actor_kind,
        }
    }

    #[must_use]
    pub fn is_trace_replay(&self) -> bool {
        matches!(self, Self::TraceReplay(_))
    }
}

/// One in-process call, as the window received it.
pub struct LocalCall<'a> {
    pub capability_id: &'a str,
    pub capability_version: u32,
    pub input: Value,
    pub origin: ActionOrigin,
}

/// A call past every refusal, its intent on the trace: the handler runs next
/// with `actor` and `input`, and [`finish`] closes it.
pub struct Prepared<H: ?Sized, A> {
    pub action: Arc<RegisteredAction<H, A>>,
    pub actor: ActorContext,
    /// The resolved input, as the trace line records it.
    pub input: Value,
    origin: ActionOrigin,
    trace: Box<dyn ControlTrace>,
    entry: TraceEntry,
    /// The recording whose trace holds the call; `None` outside every replay.
    session_path: Option<PathBuf>,
}

impl<H: ?Sized, A> Prepared<H, A> {
    /// The operator a replayed call's objects are attributed to: the one the
    /// recorded run named. `None` for every other origin.
    #[must_use]
    pub fn replayed_author(&self) -> Option<RecordedActor> {
        match &self.origin {
            ActionOrigin::TraceReplay(recorded) => Some((**recorded).clone()),
            ActionOrigin::Human | ActionOrigin::Remote(_) | ActionOrigin::LaunchHook(_) => None,
        }
    }
}

/// Everything before the handler: refusals, the actor, the validated and
/// resolved input, and the intent line. `replaying` is the active tab's
/// recording and logical replay time, `None` on a live tab. `local_actor`
/// mints the window's own actor and is `None` without a process identity,
/// which refuses every call. `sequence` advances only once the call is past
/// every refusal but the intent line's.
///
/// # Errors
///
/// `control.capability_unavailable` without an identity, for a replay of an
/// action no trace holds, for a resolved input the canonical schema refuses,
/// and when the intent cannot be written; `control.capability_unknown` for an
/// unregistered capability; `control.invalid_request` for input the schema
/// refuses, or whatever the resolver refuses.
pub fn prepare<H: ?Sized, A, F>(
    registry: &ActionRegistry<H, A>,
    host: &H,
    call: LocalCall<'_>,
    replaying: Option<(PathBuf, i64)>,
    sequence: &mut u64,
    local_actor: Option<F>,
) -> Result<Prepared<H, A>, ControlError>
where
    F: FnOnce(ActorKind, Option<String>) -> ActorContext,
{
    let LocalCall {
        capability_id,
        capability_version,
        input,
        origin,
    } = call;
    let actor_kind = origin.actor_kind();
    let Some(local_actor) = local_actor else {
        return Err(known_error(
            codes::CAPABILITY_UNAVAILABLE,
            "local actions need a process identity, which failed to generate",
            false,
        ));
    };
    let action = registry
        .lookup(capability_id, capability_version)
        .ok_or_else(|| {
            known_error(
                codes::CAPABILITY_UNKNOWN,
                "capability ID or version is not a registered action",
                false,
            )
        })?;
    let hook = matches!(origin, ActionOrigin::LaunchHook(_));
    let traced = action.traced(origin.is_trace_replay())? && !hook;
    let actor = match &origin {
        // A remote caller's actor is what the connection proved at the
        // handshake, so an agent cannot sign an action as the trader.
        ActionOrigin::Remote(actor) | ActionOrigin::LaunchHook(actor) => (**actor).clone(),
        ActionOrigin::Human => local_actor(actor_kind, None),
        ActionOrigin::TraceReplay(_) => local_actor(actor_kind, Some(REPLAYED_REASON.to_owned())),
    };
    // What the caller asked becomes what will happen, before the intent
    // line is written: a trace entry names the bar that was marked, not
    // "wherever the pointer is". A replayed entry is already resolved and
    // is validated against that same shape instead.
    let input = if origin.is_trace_replay() {
        action
            .canonical
            .validate(&input)
            .map_err(|error| ControlError::invalid_request(error.to_string()))?;
        input
    } else {
        action
            .input
            .validate(&input)
            .map_err(|error| ControlError::invalid_request(error.to_string()))?;
        let resolved = (action.resolve)(host, &actor, input)?;
        action.canonical.validate(&resolved).map_err(|error| {
            known_error(
                codes::CAPABILITY_UNAVAILABLE,
                format!("the action resolved an input it cannot record: {error}"),
                false,
            )
        })?;
        resolved
    };

    // A replaying tab records the action at its logical time; a live tab, or
    // an action outside every replay, records nothing. A replayed entry is
    // the trace speaking; recording it again would double the sidecar on
    // every run.
    let replaying = replaying.filter(|_| traced);
    let mut trace: Box<dyn ControlTrace> = match &replaying {
        Some((session_path, _)) if !origin.is_trace_replay() => {
            Box::new(ReplayTraceFile::open(session_path).map_err(|error| {
                known_error(
                    codes::CAPABILITY_UNAVAILABLE,
                    format!("the replay's control trace cannot be written: {error}"),
                    true,
                )
            })?)
        }
        Some(_) | None => Box::new(NoTrace),
    };
    let replay_elapsed_ms = replaying.as_ref().map_or(0, |(_, elapsed)| *elapsed);
    let trace_sequence = WireU64::new(*sequence);
    *sequence = sequence.saturating_add(1);
    let entry = TraceEntry {
        trace_version: TRACE_VERSION,
        replay_elapsed_ms,
        sequence: trace_sequence,
        actor_kind,
        client_name: actor.client_name.clone(),
        capability_id: action.descriptor.id.clone(),
        capability_version: action.descriptor.version,
        canonical_input: input.clone(),
        expected_revisions: Vec::new(),
        result_code: None,
        result_digest: None,
    };
    trace.append_intent(&entry).map_err(|error| {
        known_error(
            codes::CAPABILITY_UNAVAILABLE,
            format!("the action could not be recorded before it ran: {error}"),
            true,
        )
    })?;
    Ok(Prepared {
        action,
        actor,
        input,
        origin,
        trace,
        entry,
        session_path: replaying.map(|(session_path, _)| session_path),
    })
}

/// Everything after the handler: the result checked against the output
/// schema, the result line appended, and — for every origin but the trace's
/// own re-injection — the recording's walk taught the action, so an
/// in-session restart replays exactly what a fresh process would.
///
/// Returns the call's outcome, and separately whether its result line was
/// written: a failed append leaves the outcome standing and the trace
/// incomplete, for the caller to report.
pub fn finish<H: ?Sized, A>(
    prepared: Prepared<H, A>,
    outcome: Result<Value, ControlError>,
    walks: &mut TraceWalks,
) -> (Result<Value, ControlError>, Result<(), TraceError>) {
    let Prepared {
        action,
        origin,
        mut trace,
        mut entry,
        session_path,
        ..
    } = prepared;
    let outcome = outcome.and_then(|result| {
        action
            .output
            .validate(&result)
            .map(|()| result)
            .map_err(|error| ControlError::invalid_request(error.to_string()))
    });
    entry.result_code = Some(match &outcome {
        Ok(_) => crate::ids::static_id(ErrorCode::new("control.ok")),
        Err(error) => error.code.clone(),
    });
    entry.result_digest = outcome.as_ref().ok().and_then(result_digest);
    let recorded = trace.append_result(&entry);
    if recorded.is_ok()
        && !origin.is_trace_replay()
        && let Some(session_path) = &session_path
        && let Some(walk) = walks.get_mut(session_path)
    {
        walk.record_this_pass(entry);
    }
    (outcome, recorded)
}

/// The identity a human action in the window is attributed with: one
/// principal and one "connection" per process, generated with the instance
/// identity; it is how the journal tells the human from a remote client.
#[derive(Clone, Debug)]
pub struct UiActor {
    pub principal_id: PrincipalId,
    pub connection_id: ConnectionId,
}

impl UiActor {
    /// The window's own actor for one action, named [`UI_ACTOR_CLIENT_NAME`]
    /// and carrying request id `ui-<next>`; `next` advances by one.
    /// `now_unix_ms` is the caller's clock.
    #[must_use]
    pub fn mint(
        &self,
        next: &mut u64,
        actor_kind: ActorKind,
        reason: Option<String>,
        now_unix_ms: i64,
    ) -> ActorContext {
        let request_id =
            RequestId::new(format!("ui-{next}")).invariant("generated request ID is valid");
        *next = next.saturating_add(1);
        ActorContext {
            actor_kind,
            principal_id: self.principal_id.clone(),
            client_name: UI_ACTOR_CLIENT_NAME.to_owned(),
            connection_id: self.connection_id.clone(),
            request_id,
            reason,
            requested_at_unix_ms: now_unix_ms,
        }
    }
}

/// The envelope an in-process read is prepared from: request id
/// `ui-read-<next>`, capability version 1, no revisions, no idempotency key,
/// no dry run. `next` advances only once the envelope is built.
///
/// # Errors
///
/// `control.invalid_request` for a malformed capability id.
pub fn read_envelope(
    instance_id: &InstanceId,
    next: &mut u64,
    capability_id: &str,
    payload: Value,
) -> Result<RequestEnvelope, ControlError> {
    let envelope = RequestEnvelope {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        request_id: RequestId::new(format!("ui-read-{next}"))
            .invariant("generated request ID is valid"),
        instance_id: instance_id.clone(),
        capability_id: CapabilityId::new(capability_id).map_err(|error| {
            ControlError::invalid_request(format!("invalid capability ID: {error}"))
        })?,
        capability_version: 1,
        expected_revisions: Vec::new(),
        idempotency_key: None,
        dry_run: false,
        reason: None,
        payload,
    };
    *next = next.saturating_add(1);
    Ok(envelope)
}

#[cfg(test)]
#[path = "local_invoke_tests.rs"]
mod local_invoke_tests;
