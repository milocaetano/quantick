//! The UI-thread host of `quantick-gateway`: the access seat, the evidence and the frame drain.

use quantick_shell_runtime::metrics::instant_now;
use std::{sync::Arc, time::Instant};

use quantick_control::{
    error::{ControlError, codes},
    id::ConnectionId,
    limits::CONTROL_UI_MAX_REQUESTS_PER_FRAME,
    wire::WireU64,
};
use quantick_gateway::{
    AccessSeat, Door, DrainObservation, GatewayOptions, UiRequest, drain_bounded_since,
};

use crate::app::ControlWindow;
use quantick_shell_runtime::metrics;

use super::{
    actions::ActionRegistry,
    contract::{
        DeferredActionResult, ObserverContract, PreparedDispatch, UiReadContext, UiReadExecution,
    },
    evidence,
    evidence::{EvidenceStore, RawScreenshot},
    journal::{EventJournal, NewEvent},
    registry::ProjectionRegistry,
    types::known_error,
};
#[cfg(test)]
use quantick_control::limits::CONTROL_UI_BUDGET_US;
#[cfg(test)]
use quantick_control_host::gateway_limits::GatewayLimits;
#[cfg(test)]
use std::{path::PathBuf, time::Duration};

mod local_action;
mod panel;
mod screenshot;
#[cfg(test)]
pub(crate) use screenshot::deliver_screenshot;
mod semantic;
mod trace_replay;

use semantic::SemanticBaseline;
use trace_replay::TraceWalks;
// `runtime_id_bytes` is re-exported: `control/mod.rs` reaches it by path.
pub(crate) use quantick_gateway::runtime_id_bytes;

/// What the launch hooks call themselves. A name, never a disguise: the
/// object they place says an assistant put it there.
#[cfg(any(feature = "control-harness", feature = "scenario-harness", test))]
const HOOK_ACTOR_CLIENT_NAME: &str = "launch hook (agent)";
/// Take a mark of what is under the pointer (`attention.mark.create`).
pub(crate) const MARK_SHORTCUT: eframe::egui::KeyboardShortcut =
    eframe::egui::KeyboardShortcut::new(eframe::egui::Modifiers::CTRL, eframe::egui::Key::M);
/// Captures that may be waiting on one rasterised frame at once.
///
/// Small on purpose: each holds a response worker and its deadline, and the
/// window only ever produces one image per arming, so a queue deeper than the
/// frame budget's own request ceiling would buy nothing. A capture that
/// arrives with the queue full is answered without an image and says so.
const CONTROL_MAX_SCREENSHOT_WAITERS: usize = CONTROL_UI_MAX_REQUESTS_PER_FRAME;
/// What the window tells the trader when a picture of it leaves the process.
///
/// Not optional and not configurable: a screenshot is the one observer read
/// that copies the screen itself, and the person at it is told every time
/// (threat model O-18).
const SCREENSHOT_NOTICE: &str = "Your assistant captured a picture of this window.";
/// How long before its own deadline a waiting capture gives up on the window.
///
/// `execute_on_ui` refuses an expired request before it runs anything, so a
/// capture that waited to the last millisecond could only ever answer
/// `control.timeout`. This is the room the honest answer needs: a bundle with
/// the text, the events and the configuration it could collect, and a coded
/// gap saying the frame never arrived. Generous next to the microseconds a
/// capture costs, and small next to the five-second request timeout.
const CONTROL_SCREENSHOT_GRACE_MS: u64 = 250;

pub(crate) use quantick_control_handlers::local_invoke::{ActionOrigin, RecordedActor};

/// The tier a permission belongs to, answered beside the authority table.
pub(super) use quantick_control_host::authority::{
    is_annotate_permission, is_cockpit_permission, is_trade_permission,
};

/// Whether a permission belongs to the analyst tier: a private read. The
/// answer is the published scope table's, read where the table lives.
pub(super) use quantick_control_host::authority::is_private_read as is_analyst_permission;

/// UI-owned access state. It never exposes the window's port to worker threads.
pub(crate) struct ControlAccess {
    /// The access lifecycle, the next grant and the request authority.
    pub(super) seat: AccessSeat,
    projections: ProjectionRegistry,
    contract: Arc<ObserverContract>,
    #[cfg(test)]
    observed_completion: Option<retry_seams::ObservedCompletion>,
    /// The semantic event journal. Written only on the application thread;
    /// read through the UI queue; signalled to parked waiters without a lock.
    journal: EventJournal,
    actions: Arc<ActionRegistry>,
    /// What the frame emitter last saw; `None` until access is enabled, so a
    /// disabled gateway costs the frame nothing and an enabled one records
    /// changes, not the state it found.
    semantic_baseline: Option<SemanticBaseline>,
    next_ui_request: u64,
    /// Set for the duration of one replayed action: who the recorded run
    /// attributed it to.
    replayed_author: Option<RecordedActor>,
    next_trace_sequence: u64,
    /// The control trace of every replaying recording.
    trace_reinjection: TraceWalks,
    /// The retained evidence bundles. The same handle the contract holds, so
    /// a worker paging a bundle and the window emptying the store are talking
    /// about one thing.
    evidence: EvidenceStore,
    captures: screenshot::CaptureService,
}

impl ControlAccess {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_strategy_describe(false).expect("built-in control registries are valid")
    }

    /// The control plane for a launch, or none when a built-in registry is
    /// invalid: the app then runs without it, and the log says why.
    pub fn launch(available: bool) -> Option<Self> {
        Self::with_strategy_describe(available)
            .map_err(|error| {
                tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "CONTROL_PLANE_UNAVAILABLE", %error, action = "run_without_control_plane", "a built-in control registry is invalid");
            })
            .ok()
    }

    /// The control plane's registries; an error means a built-in registry is
    /// invalid, and the caller runs the app without the control plane.
    pub fn with_strategy_describe(available: bool) -> Result<Self, Box<dyn std::error::Error>> {
        let projections = super::standard_registry()?;
        let actions = Arc::new(super::actions::standard_actions(available)?);
        let evidence = EvidenceStore::new();
        let contract = Arc::new(ObserverContract::new(
            &projections,
            Arc::clone(&actions),
            evidence.clone(),
            crate::control::system::BUILD,
        )?);
        let (journal, journal_ticks) = EventJournal::new();
        let seat = AccessSeat::new(
            contract.default_grant(),
            crate::control::system::BUILD,
            journal.signal(),
            journal_ticks,
        );
        Ok(Self {
            seat,
            projections,
            contract,
            #[cfg(test)]
            observed_completion: None,
            journal,
            actions,
            semantic_baseline: None,
            next_ui_request: 1,
            replayed_author: None,
            next_trace_sequence: 1,
            trace_reinjection: TraceWalks::default(),
            evidence,
            captures: screenshot::CaptureService::default(),
        })
    }

    /// Whom an object this call produces belongs to, when the call is a
    /// trace replaying a recorded action. `None` on every ordinary call: the
    /// acting actor is the author.
    pub(crate) fn recorded_author(&self) -> Option<&RecordedActor> {
        self.replayed_author.as_ref()
    }

    /// Journal one event at the moment it is recorded, by the window's clock.
    pub(crate) fn append_event(&mut self, event: NewEvent) -> WireU64 {
        self.journal.record(event, metrics::wall_clock_ms())
    }

    /// One request on the application thread: the seat's authority check,
    /// re-made at the moment it runs, and then the read or the action itself.
    fn execute_on_ui(
        &mut self,
        app: &mut ControlWindow,
        request: &UiRequest,
    ) -> Result<UiReadExecution, ControlError> {
        // Fresh: a deadline is checked at the moment the request runs.
        if request.deadline <= instant_now() {
            return Err(request.started.interrupted(codes::TIMEOUT, false));
        }
        let instance_id = self.seat.admit(request)?;

        // The response worker can cancel queued work even after our deadline
        // check. Both sides arbitrate the same transition before any action.
        if !request.started.try_start() {
            return Err(request.started.interrupted(codes::TIMEOUT, false));
        }
        if let PreparedDispatch::Action(action) = &request.prepared.dispatch {
            let Some(actor) = request.actor.clone() else {
                return Err(known_error(
                    codes::CAPABILITY_UNAVAILABLE,
                    "an action reached the application thread without the connection's actor",
                    false,
                ));
            };
            let action = action.clone();
            let result = self.invoke_local_action(
                app,
                action.capability_id.as_str(),
                action.capability_version,
                action.input,
                ActionOrigin::Remote(actor),
            )?;
            return Ok(Box::new(DeferredActionResult(result)) as UiReadExecution);
        }

        let Some(identity) = self.seat.identity() else {
            return Err(known_error(
                codes::CAPABILITY_UNAVAILABLE,
                "an admitted request ran without this instance's identity",
                false,
            ));
        };
        let previous = if let Some(window) = request.window_id {
            let previous = app.present_capture_window(window)?;
            let scene = self
                .captures
                .frames
                .scene(window)
                .map(|painted| painted.scene.clone());
            // Only an image uses its earlier painted scene. A plain read runs
            // on the target's matching paint and reads that paint's own chrome.
            if request.prepared.dispatch.needs_screenshot() {
                app.set_capture_scene(Some(
                    scene.unwrap_or_else(|| screenshot::unpainted_scene(app, window)),
                ));
                self.captures.screenshot = self.captures.frames.take_image(window);
            }
            Some(previous)
        } else {
            None
        };
        let session = identity.session();
        let result = request.prepared.dispatch.execute_ui(&mut UiReadContext {
            projections: &mut self.projections,
            journal: &self.journal,
            app,
            instance_id: &instance_id,
            session: &session,
            evidence: &self.evidence,
            screenshot: &mut self.captures.screenshot,
            window_id: request.window_id,
        });
        app.set_capture_scene(None);
        if let Some(previous) = previous {
            app.present_capture_window(previous)?;
        }
        result
    }

    pub fn begin_frame(&mut self, app: &mut ControlWindow, ctx: &eframe::egui::Context) {
        // A fresh reading, not the frame's `now`: the request budget is timed
        // from the gateway's own start, after the stages before it.
        self.begin_frame_since(app, ctx, instant_now());
    }

    /// [`Self::begin_frame`], timed from `frame_started` rather than from the
    /// call. Production passes the call's own instant; the test seam passes
    /// one far enough back that the frame's request budget is already spent,
    /// which is what a loaded machine's frame prelude does.
    fn begin_frame_since(
        &mut self,
        app: &mut ControlWindow,
        ctx: &eframe::egui::Context,
        frame_started: Instant,
    ) {
        self.captures.served = 0;
        self.captures.service_us = 0;
        let door = self.seat.poll_lifecycle();
        self.settle_door(door);
        let statuses_have_more = self.seat.poll_statuses(frame_started);
        let Some(requests) = self.seat.runtime().map(|runtime| runtime.requests.clone()) else {
            self.seat.record_drain(DrainObservation::default());
            if statuses_have_more {
                ctx.request_repaint();
            }
            return;
        };

        self.captures.harvest_rendered(app);
        self.emit_semantic_changes(app);
        // What the waiters spend, the drain does not get to spend again. They
        // are the same work against the same frame, so the ceiling has to be
        // one number: four captures served here plus four admitted below would
        // be eight projection passes in a frame documented to admit four.
        let already_served = self.serve_awaiting_screenshot(app, ctx, frame_started);

        // The drain owns `self` for the whole pass: an action runs through the
        // same `invoke_local_action` the hotkey uses, which needs the journal
        // and the trace mutably, so no field can stay borrowed across it.
        // Existing paint waiters keep their frame slots. New arrivals cannot
        // fill the drain on every frame and starve matching-viewport completion.
        let reserved = quantick_control_host::window_capture::reserved_paint_slots(
            self.captures
                .awaiting
                .iter()
                .filter(|request| !request.prepared.dispatch.needs_screenshot())
                .count(),
            already_served,
        );
        let mut drain = drain_bounded_since(
            &requests,
            frame_started,
            already_served.saturating_add(reserved),
            |mut request| {
                if let Some(target) = request.prepared.dispatch.window_target() {
                    match app.pin_capture_window(target) {
                        Ok(window) => request.window_id = Some(window),
                        Err(error) => {
                            let _ = request.response.try_send(Err(error));
                            return;
                        }
                    }
                }
                if self.defer_for_screenshot(&request, ctx) {
                    self.captures.awaiting.push_back(request);
                    return;
                }
                if request.window_id.is_some() && request.prepared.dispatch.needs_paint() {
                    let _ = request.response.try_send(Err(known_error(
                        codes::BACKPRESSURE,
                        "native capture queue is full",
                        true,
                    )));
                    return;
                }
                let result = self.execute_on_ui(app, &request);
                let _ = request.response.try_send(result);
                #[cfg(test)]
                self.observe_completion_for_test(&request.prepared.envelope.request_id);
            },
        );
        drain.processed = drain.processed.saturating_sub(reserved);
        self.captures.served = drain.processed;
        self.captures.service_us = quantick_gateway::elapsed_us_since(frame_started);
        self.seat.record_drain(drain);
        // A rasterised frame is worth exactly one frame. Whatever is still
        // holding it here was not claimed by any capture this pass — the
        // capture that asked timed out, or the hook gave up — and a picture
        // kept past its frame is a picture of some other chart, which is the
        // one thing the capture revision promises it is not. Dropping it also
        // returns the framebuffer instead of parking tens of megabytes for the
        // rest of the session.
        self.captures.screenshot = None;
        self.prune_frames();
        if statuses_have_more
            || self.seat.last_drain().queue_has_more
            || !self.captures.awaiting.is_empty()
        {
            ctx.request_repaint();
        }
    }

    /// Record the semantic changes since the last frame; with access disabled
    /// nothing runs at all, the journal starts when the human opens the door
    /// and records changes, not the state it found.
    fn emit_semantic_changes(&mut self, app: &ControlWindow) {
        let Some(mut baseline) = self.semantic_baseline.take() else {
            self.semantic_baseline = Some(SemanticBaseline::capture(app));
            return;
        };
        baseline.emit(app, &mut self.journal, metrics::wall_clock_ms());
        self.semantic_baseline = Some(baseline);
    }

    pub fn needs_frame_service(&self) -> bool {
        !self.seat.is_disabled()
    }

    /// Drop what came through a door that just closed: the retained
    /// evidence, and the semantic baseline, so a reopened door records
    /// changes, not the state it found. Every transition the seat makes
    /// answers here.
    fn settle_door(&mut self, door: Door) {
        if door == Door::Closed {
            self.semantic_baseline = None;
            self.forget_evidence();
        }
    }

    /// Grant exactly these scopes to the next connection: see
    /// [`AccessSeat::configure_scopes`].
    #[cfg(any(feature = "control-harness", test))]
    pub(crate) fn configure_scopes(
        &mut self,
        scopes: &str,
    ) -> Result<(), quantick_gateway::GatewayError> {
        let selectable = self.contract.selectable_permissions();
        self.seat
            .configure_scopes(scopes, selectable.map(|item| &item.id))
    }

    pub fn is_enabled(&self) -> bool {
        self.seat.is_enabled()
    }

    /// Enable observer access with the reviewed defaults. The panel button, the
    /// `QUANTICK_CONTROL_ACCESS` hook and tests all arrive here; there is no
    /// second path to an enabled gateway.
    pub fn enable(&mut self, ctx: &eframe::egui::Context) {
        self.request_enable(ctx, GatewayOptions::default());
    }

    fn request_enable(&mut self, ctx: &eframe::egui::Context, options: GatewayOptions) {
        let repaint = ctx.clone();
        self.seat
            .request_enable(self.contract.clone(), options, move || {
                repaint.request_repaint()
            });
    }

    fn request_disable(&mut self) {
        let door = self.seat.request_disable();
        self.settle_door(door);
    }

    /// Revoke one authenticated client: its queued work is refused before
    /// dispatch and its socket is closed. The panel's per-client button and
    /// tests arrive here.
    pub(crate) fn revoke(&mut self, connection_id: ConnectionId) {
        self.seat.revoke(connection_id);
        self.prune_frames();
    }

    pub fn shutdown_for_exit(&mut self) {
        let door = self.seat.shutdown_for_exit();
        self.settle_door(door);
    }
}

#[cfg(test)]
impl ControlAccess {
    pub fn journal(&self) -> &EventJournal {
        &self.journal
    }
}

/// Test-only handles on the gateway, apart from the shipped impl.
#[cfg(test)]
impl ControlAccess {
    pub(crate) fn enable_for_test(
        &mut self,
        ctx: &eframe::egui::Context,
        descriptor_directory: PathBuf,
        request_queue_capacity: usize,
    ) {
        let options = GatewayOptions {
            limits: GatewayLimits {
                request_queue_capacity,
                ..GatewayLimits::default()
            },
            descriptor_directory: Some(descriptor_directory),
            ..GatewayOptions::default()
        };
        self.request_enable(ctx, options);
    }

    pub(crate) fn enable_for_test_with_limits(
        &mut self,
        ctx: &eframe::egui::Context,
        descriptor_directory: PathBuf,
        request_queue_capacity: usize,
        request_timeout: Duration,
        max_connections: usize,
    ) {
        let options = GatewayOptions {
            limits: GatewayLimits {
                request_queue_capacity,
                request_timeout,
                max_connections,
                ..GatewayLimits::default()
            },
            descriptor_directory: Some(descriptor_directory),
            ..GatewayOptions::default()
        };
        self.request_enable(ctx, options);
    }

    /// One frame whose request budget was spent before the frame service ran,
    /// as a loaded machine's frame prelude spends it. Everything the frame
    /// does after that is the production path, unchanged.
    pub(crate) fn begin_frame_over_budget_for_test(
        &mut self,
        app: &mut ControlWindow,
        ctx: &eframe::egui::Context,
    ) {
        let spent = Duration::from_micros(CONTROL_UI_BUDGET_US + 1);
        let started = Instant::now()
            .checked_sub(spent)
            .expect("the monotonic clock reaches back one frame budget");
        self.begin_frame_since(app, ctx, started);
    }

    pub(crate) fn disable_for_test(&mut self) {
        self.request_disable();
    }

    pub(crate) fn queued_requests_for_test(&self) -> usize {
        self.seat.runtime().map_or(0, |runtime| {
            runtime.requests.len()
                + self
                    .captures
                    .awaiting
                    .iter()
                    .filter(|request| !request.prepared.dispatch.needs_screenshot())
                    .count()
        })
    }

    pub(crate) fn descriptor_path_for_test(&self) -> Option<PathBuf> {
        self.seat
            .runtime()
            .map(|runtime| runtime.public.descriptor_path.clone())
    }

    pub(crate) fn is_disabled_for_test(&self) -> bool {
        self.seat.is_disabled()
    }

    pub(crate) fn connection_ids_for_test(&self) -> Vec<ConnectionId> {
        self.seat.connections().keys().cloned().collect()
    }
}

// Declared here, beside the test module, rather than with the production
// modules at the top: `operability::sources` reads a file up to its first
// `#[cfg(test)]` module, and a seam declared above the shortcuts would hide
// `MARK_SHORTCUT` from the behaviour matrix's walk.
#[cfg(test)]
#[path = "gateway/tests/retry_seams_tests.rs"]
mod retry_seams;
#[cfg(test)]
pub(crate) use retry_seams::ServedRequest;
#[cfg(test)]
mod tests;
