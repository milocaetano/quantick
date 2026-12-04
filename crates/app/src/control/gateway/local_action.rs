//! The in-process door: invoking a registered action or read from inside the
//! application -- the hotkey, a launch hook, a test, a replayed trace entry.
//!
//! The same door a remote client comes through, minus the socket: the same
//! registered handler, the same schemas, the same `ObserverContract::prepare`
//! for a read. What this file adds is what only the inside knows -- the
//! trusted actor the window vouches for, and the recording the active tab
//! replays; what is refused and traced around an action's handler is
//! `quantick_control_handlers::local_invoke`'s. It decides nothing about
//! permission: an action's grant is the caller's, and a read's is the scopes
//! the trader configured.
//!
//! Rate class: per request. An action is a human gesture; opening the trace
//! sidecar is rare and off the frame path.

use quantick_control::{
    error::ControlError,
    id::RequestId,
    wire::{ActorContext, ActorKind},
};
use serde_json::Value;

use crate::{app::ControlWindow, metrics};

#[cfg(any(feature = "control-harness", test))]
use super::super::contract::{PreparedDispatch, UiReadContext};
#[cfg(any(feature = "control-harness", test))]
use super::super::types::known_error;
#[cfg(any(feature = "control-harness", feature = "scenario-harness", test))]
use super::HOOK_ACTOR_CLIENT_NAME;
use super::{ActionOrigin, ControlAccess, ProcessIdentity, RecordedActor, UI_ACTOR_CLIENT_NAME};
#[cfg(any(feature = "control-harness", test))]
use quantick_control::{
    error::codes,
    handshake::{CURRENT_PROTOCOL_VERSION, ProtocolLimits},
    wire::RequestEnvelope,
};
use quantick_control_handlers::local_invoke::{self, LocalCall};

impl ControlAccess {
    /// Each frame: every recording a tab is playing with a control trace
    /// beside it re-injects the recorded actions at their logical replay
    /// time (contract §11), through this same door. When an entry is due is
    /// `TraceWalks::collect_due`'s. Runs whether or not local access is
    /// enabled: replay determinism does not depend on a client being
    /// connected.
    pub(crate) fn service_replay_trace(&mut self, app: &mut ControlWindow) {
        let tabs = app.tab_reads().tabs();
        let due = self.trace_reinjection.collect_due(
            || super::trace_replay::playing(tabs),
            &mut self.next_trace_sequence,
            super::trace_replay::load_trace_for_reinjection,
        );
        for entry in due {
            if let Err(error) = self.invoke_local_action(
                app,
                entry.capability_id.as_str(),
                entry.capability_version,
                entry.canonical_input,
                ActionOrigin::TraceReplay(Box::new(RecordedActor {
                    actor_kind: entry.actor_kind,
                    client_name: entry.client_name.clone(),
                })),
            ) {
                tracing::warn!(
                    target: "quantick::control",
                    event_code = "CONTROL_TRACE_REPLAY_REFUSED",
                    capability = %entry.capability_id,
                    version = entry.capability_version,
                    code = %error.code,
                    "a traced action was refused on replay"
                );
            }
        }
    }

    /// Invoke one registered action from inside the application — the hotkey,
    /// the `QUANTICK_CONTROL_MARK` hook, a test, or a replayed trace entry.
    /// What is refused, validated and traced around the handler is
    /// [`local_invoke`]'s; the window supplies the active tab's replay and
    /// its own actor, runs the handler, and logs a result the trace missed.
    pub(crate) fn invoke_local_action(
        &mut self,
        app: &mut ControlWindow,
        capability_id: &str,
        capability_version: u32,
        input: Value,
        origin: ActionOrigin,
    ) -> Result<Value, ControlError> {
        let replaying = {
            let tabs = app.tab_reads().tabs();
            let active = app
                .tab_reads()
                .active_tab_index()
                .min(tabs.len().saturating_sub(1));
            tabs.get(active)
                .and_then(|tab| tab.link.replay.as_ref())
                .map(|link| (link.session.path.clone(), link.status.elapsed_ms()))
        };
        let next_ui_request = &mut self.next_ui_request;
        let local_actor = self.identity.as_ref().map(|identity| {
            move |kind, reason| local_actor_of(identity, next_ui_request, kind, reason)
        });
        let call = LocalCall {
            capability_id,
            capability_version,
            input,
            origin,
        };
        let prepared = local_invoke::prepare(
            &self.actions,
            &*app,
            call,
            replaying,
            &mut self.next_trace_sequence,
            local_actor,
        )?;
        // A rerun attributes what it produces to the operator the recorded
        // run named, so a replayed session carries the same authorship the
        // original did. Set here rather than earlier, and cleared immediately
        // after: every refusal above returns without running a handler, and a
        // stale author left behind would sign the *next* action's object with
        // the recorded run's operator — or, when that operator was the trader,
        // leave an agent's object carrying no author at all.
        self.replayed_author = prepared.replayed_author();
        let outcome = (prepared.action.handler)(app, self, &prepared.actor, &prepared.input);
        self.replayed_author = None;
        // A setting an action changed is the asset's before the next read.
        app.tabs_mut().file_asset_bubbles();
        let (outcome, recorded) =
            local_invoke::finish(prepared, outcome, &mut self.trace_reinjection);
        if let Err(error) = recorded {
            tracing::warn!(
                target: "quantick::control",
                event_code = "CONTROL_TRACE_RESULT_FAILED",
                error = %error,
                "the control trace did not record an action's result"
            );
        }
        outcome
    }

    /// Invoke one registered *read* from inside the application — a launch
    /// hook, or a test.
    ///
    /// The same door a remote client comes through: the same
    /// [`ObserverContract::prepare`], the same permission check against the
    /// scopes the trader configured, the same invocation, the same
    /// serialization. Only the socket is missing. A read reachable one way
    /// from the outside and another way from the inside would be two
    /// implementations of one contract, and the second would be the one
    /// nobody tests.
    ///
    /// The gateway does not have to be enabled: a read costs nothing until it
    /// is asked for, and refusing it because no door is open would make the
    /// hook prove something other than what a client would see.
    ///
    /// [`ObserverContract::prepare`]: crate::control::contract::ObserverContract::prepare
    #[cfg(any(feature = "control-harness", test))]
    pub(crate) fn invoke_local_read(
        &mut self,
        app: &mut ControlWindow,
        capability_id: &str,
        input: Value,
    ) -> Result<Value, ControlError> {
        let Some(identity) = self.identity.as_ref() else {
            return Err(known_error(
                codes::INSTANCE_GONE,
                "the running instance has no control identity",
                false,
            ));
        };
        let instance_id = identity.instance_id.clone();
        let session = identity.session();
        let envelope = RequestEnvelope {
            protocol_version: CURRENT_PROTOCOL_VERSION,
            request_id: RequestId::new(format!("ui-read-{}", self.next_ui_request))
                .expect("generated request ID is valid"),
            instance_id: instance_id.clone(),
            capability_id: quantick_control::id::CapabilityId::new(capability_id).map_err(
                |error| ControlError::invalid_request(format!("invalid capability ID: {error}")),
            )?,
            capability_version: 1,
            expected_revisions: Vec::new(),
            idempotency_key: None,
            dry_run: false,
            reason: None,
            payload: input,
        };
        self.next_ui_request = self.next_ui_request.saturating_add(1);
        let prepared = self.contract.prepare(envelope, &self.configured_scopes)?;
        let profile = self.configured_profile();
        match &prepared.dispatch {
            PreparedDispatch::Worker(_) => prepared
                .dispatch
                .execute_worker(
                    self.contract.as_ref(),
                    &instance_id,
                    &profile,
                    &self.configured_scopes,
                    &ProtocolLimits::default(),
                    crate::metrics::wall_clock_ms(),
                )
                .expect("a worker dispatch always answers on the worker path"),
            PreparedDispatch::Ui(_) => {
                let window = prepared
                    .dispatch
                    .window_target()
                    .map(|requested| app.pin_capture_window(requested))
                    .transpose()?;
                let previous = window
                    .map(|window| app.present_capture_window(window))
                    .transpose()?;
                if let Some(window) = window {
                    self.captures.screenshot = self.captures.frames.take_image(window);
                    if self.captures.screenshot.is_some() {
                        app.set_capture_scene(
                            self.captures
                                .frames
                                .scene(window)
                                .map(|painted| painted.scene.clone()),
                        );
                    }
                }
                let execution = prepared.dispatch.execute_ui(&mut UiReadContext {
                    projections: &mut self.projections,
                    journal: &self.journal,
                    app,
                    instance_id: &instance_id,
                    session: &session,
                    evidence: &self.evidence,
                    screenshot: &mut self.captures.screenshot,
                    window_id: window,
                });
                app.set_capture_scene(None);
                if let Some(previous) = previous {
                    app.present_capture_window(previous)?;
                }
                self.captures.local_window = None;
                let execution = execution?;
                execution
                    .into_serialized()
                    .map(|serialized| serialized.result)
            }
            PreparedDispatch::Parked(_) | PreparedDispatch::Action(_) => Err(known_error(
                codes::CAPABILITY_UNAVAILABLE,
                "only registered reads are invoked from inside the application",
                false,
            )),
        }
    }

    /// The actor a launch hook acts as: an agent, named for what it is, so
    /// nothing it places can pass for the trader's own hand and a screenshot
    /// shows exactly what a connected assistant would have produced.
    #[cfg(any(feature = "control-harness", feature = "scenario-harness", test))]
    pub(crate) fn hook_agent_actor(&mut self) -> Option<ActorContext> {
        self.identity.as_ref()?;
        let mut actor = self.local_actor(ActorKind::Agent, Some("launch hook".to_owned()));
        actor.client_name = HOOK_ACTOR_CLIENT_NAME.to_owned();
        Some(actor)
    }

    /// The trader's own hand as the journal names it, for a gesture that
    /// lands without an action call; `None` without a process identity.
    pub(crate) fn hand_actor(&mut self) -> Option<ActorContext> {
        self.identity.as_ref()?;
        Some(self.local_actor(ActorKind::HumanUi, None))
    }

    /// The trusted actor context for an action taken in this window by the
    /// human (`HumanUi`) or replayed from a control trace (`Automation`).
    fn local_actor(&mut self, actor_kind: ActorKind, reason: Option<String>) -> ActorContext {
        let identity = self
            .identity
            .as_ref()
            .expect("local actions need the process identity");
        local_actor_of(identity, &mut self.next_ui_request, actor_kind, reason)
    }
}

/// The window's own actor, minted from the process identity with the next
/// UI request id; split from [`ControlAccess::local_actor`] so the action
/// door can lend it while the registry and trace sequence stay borrowed.
fn local_actor_of(
    identity: &ProcessIdentity,
    next_ui_request: &mut u64,
    actor_kind: ActorKind,
    reason: Option<String>,
) -> ActorContext {
    let request_id =
        RequestId::new(format!("ui-{next_ui_request}")).expect("generated request ID is valid");
    *next_ui_request = next_ui_request.saturating_add(1);
    ActorContext {
        actor_kind,
        principal_id: identity.ui_actor.principal_id.clone(),
        client_name: UI_ACTOR_CLIENT_NAME.to_owned(),
        connection_id: identity.ui_actor.connection_id.clone(),
        request_id,
        reason,
        requested_at_unix_ms: metrics::wall_clock_ms(),
    }
}
