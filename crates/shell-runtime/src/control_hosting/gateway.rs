//! The UI-thread host of `quantick-gateway`: the access seat, the evidence and the frame drain.
//!
//! Generic over the window it serves: the gateway reads the window through the
//! standard families every capability docks on and [`GatewayWindow`], asks a
//! painting pass for pixels through [`WindowCapture`], and wakes the window
//! through a repaint callback, so nothing here names a toolkit.
//!
//! [`WindowCapture`]: crate::window_capture::WindowCapture

use crate::metrics::instant_now;
use std::{sync::Arc, time::Instant};

use quantick_control::{
    error::{ControlError, codes},
    id::{ConnectionId, PermissionId},
    limits::CONTROL_UI_MAX_REQUESTS_PER_FRAME,
    registry::{PermissionDescriptor, RegistryError},
    system::BuildIdentity,
    wire::WireU64,
};
use quantick_gateway::{
    AccessSeat, AccessState, Door, DrainObservation, GatewayOptions, UiRequest, drain_bounded_since,
};

use crate::metrics;

use super::contract::UiReadContext;
#[cfg(feature = "test-support")]
use quantick_control::limits::CONTROL_UI_BUDGET_US;
use quantick_control_handlers::observer::{
    DeferredActionResult, ObserverContract, PreparedDispatch, UiReadExecution,
};
use quantick_control_handlers::semantic::{SemanticBaseline, SemanticSource};
use quantick_control_handlers::standard::StandardHost;
#[cfg(feature = "test-support")]
use quantick_control_host::gateway_limits::GatewayLimits;
use quantick_control_host::{
    actions::ActionRegistry,
    authority::{
        EVIDENCE_PERMISSION_ID, is_annotate_permission, is_cockpit_permission, is_private_read,
        is_trade_permission,
    },
    evidence::EvidenceStore,
    journal::{EventJournal, NewEvent},
    projection::ProjectionRegistry,
};
use quantick_control_wire::evidence::SCREENSHOT_PERMISSION_ID;
use quantick_control_wire::local_invoke::{ActionOrigin, RecordedActor};
use quantick_control_wire::scene::SceneSnapshot;
use quantick_session::{tab::Tab, tab_shell::TabShell};
use quantick_stores::launch_env::ControlAccessLaunch;
use quantick_ui_model::access_panel::{Facts, Phase};
use quantick_workspace::arrangement::Arrangement;
#[cfg(feature = "test-support")]
use std::{path::PathBuf, time::Duration};

mod capture;
mod local_action;
mod ports;
pub mod semantic;
mod trace_replay;

use trace_replay::TraceWalks;

/// What the launch hooks call themselves. A name, never a disguise: the
/// object they place says an assistant put it there.
#[cfg(any(feature = "harness", feature = "test-support"))]
const HOOK_ACTOR_CLIENT_NAME: &str = "launch hook (agent)";
/// Captures that may be waiting on one rasterised frame at once.
///
/// Small on purpose: each holds a response worker and its deadline, and the
/// window only ever produces one image per arming, so a queue deeper than the
/// frame budget's own request ceiling would buy nothing. A capture that
/// arrives with the queue full is answered without an image and says so.
const CONTROL_MAX_SCREENSHOT_WAITERS: usize = CONTROL_UI_MAX_REQUESTS_PER_FRAME;
/// What the window tells the trader when a picture of it leaves the process.
///
/// Not optional: a screenshot is the one observer read that copies the
/// screen itself, and the person at it is told every time, also when the
/// launch granted it (`QUANTICK_CONTROL_ACCESS=screenshot`; threat model O-18).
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

/// What the gateway reads of the window past the families every capability
/// docks on (`StandardHost`, which already carries the capture window's pin
/// and presentation and the attention a capture asks for): the tabs a
/// recording replays on, the scene a capture is stamped with, and the filing
/// an action ends with.
///
/// Its own trait rather than more of
/// [`WindowCapture`](crate::window_capture::WindowCapture): these are reads
/// and writes of the window's model on the application thread, while a
/// capture is a painting pass's readback, lent by the pass that paints.
pub trait GatewayWindow: StandardHost + SemanticSource {
    /// The shell the window's tabs run on.
    type Shell: TabShell;
    /// The window's open tabs.
    fn control_tabs(&self) -> &Arrangement<Tab<Self::Shell>>;
    /// The scene as the window draws it now, which a capture armed on this
    /// pass is stamped with.
    fn scene_snapshot(&self) -> SceneSnapshot;
    /// File what an action changed for each tab's asset now, so the next
    /// read reports it as the store holds it.
    fn file_asset_bubbles(&mut self);
}

/// UI-owned access state. It never exposes the window's port to worker threads.
pub struct ControlAccess<W: ?Sized + 'static> {
    /// The access lifecycle, the next grant and the request authority.
    seat: AccessSeat,
    projections: ProjectionRegistry<W>,
    contract: Arc<ObserverContract<W, ControlAccess<W>>>,
    #[cfg(feature = "test-support")]
    observed_completion: Option<retry_seams::ObservedCompletion>,
    /// The semantic event journal. Written only on the application thread;
    /// read through the UI queue; signalled to parked waiters without a lock.
    journal: EventJournal,
    actions: Arc<ActionRegistry<W, ControlAccess<W>>>,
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
    captures: capture::CaptureService,
    /// The build a bundle says it was taken on.
    build: BuildIdentity,
}

/// The four permission groups the access panel presents separately.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PermissionTier {
    /// Ordinary observation of charts and workspace state.
    Read,
    /// Private session reads (paper account, notes, logs, evidence, screenshots).
    Analyst,
    /// Chart annotation writes.
    Annotate,
    /// Workspace and layout writes.
    Cockpit,
}

impl PermissionTier {
    fn admits(self, permission: &PermissionId) -> bool {
        match self {
            Self::Read => {
                !is_annotate_permission(permission)
                    && !is_cockpit_permission(permission)
                    && !is_private_read(permission)
                    && !is_trade_permission(permission)
            }
            Self::Analyst => is_private_read(permission),
            Self::Annotate => is_annotate_permission(permission),
            Self::Cockpit => is_cockpit_permission(permission),
        }
    }
}

impl<W: StandardHost + ?Sized> ControlAccess<W> {
    /// The control plane over every standard projection (through lens `L`,
    /// stamped by [`SystemClock`](super::SystemClock)) and every standard
    /// action; an error means a built-in registry is invalid, and the caller
    /// runs the app without the control plane.
    pub fn standard<L>(
        strategy_describe: bool,
        build: BuildIdentity,
    ) -> Result<Self, Box<dyn std::error::Error>>
    where
        L: quantick_control_handlers::standard::WindowLens<W>,
    {
        let projections = quantick_control_handlers::standard::standard_projections::<W, L>(
            Arc::new(super::SystemClock),
        )?;
        let actions = quantick_control_handlers::standard::standard_actions(strategy_describe)?;
        Ok(Self::with_registries(projections, actions, build)?)
    }
}

impl<W: ?Sized + 'static> ControlAccess<W> {
    /// The access panel's reading of the current gateway state and grants.
    pub fn panel_facts(&self) -> Facts {
        let seat = self.seat();
        Facts {
            phase: match seat.state() {
                AccessState::Disabled => Phase::Disabled,
                AccessState::Enabling => Phase::Enabling,
                AccessState::Enabled(_) => Phase::Enabled,
                AccessState::Disabling(_) => Phase::Disabling,
            },
            identity_available: seat.identity().is_some(),
            cockpit: seat.grants_cockpit(),
            annotate: seat.grants_annotate(),
            analyst: seat.grants_analyst(),
        }
    }

    /// Flip the access switch on or off; turning it on starts the gateway
    /// with `wake` as its repaint callback.
    pub fn set_enabled(&mut self, on: bool, wake: impl Fn() + Send + Sync + 'static) {
        match (on, self.seat().state()) {
            (true, AccessState::Disabled) if self.seat().identity().is_some() => {
                self.enable(wake);
            }
            (false, AccessState::Enabling | AccessState::Enabled(_)) => self.request_disable(),
            _ => {}
        }
    }

    /// Selectable permissions belonging to `tier`, in contract order.
    pub fn selectable_permissions(
        &self,
        tier: PermissionTier,
    ) -> impl Iterator<Item = &PermissionDescriptor> {
        self.contract
            .selectable_permissions()
            .filter(move |descriptor| tier.admits(&descriptor.id))
    }

    /// The control plane over these registries, stamping bundles with `build`.
    pub fn with_registries(
        projections: ProjectionRegistry<W>,
        actions: ActionRegistry<W, Self>,
        build: BuildIdentity,
    ) -> Result<Self, RegistryError> {
        let actions = Arc::new(actions);
        let evidence = EvidenceStore::new();
        let contract = Arc::new(ObserverContract::new(
            &projections,
            Arc::clone(&actions),
            evidence.clone(),
            build,
        )?);
        let (journal, journal_ticks) = EventJournal::new();
        let seat = AccessSeat::new(
            contract.default_grant(),
            build,
            journal.signal(),
            journal_ticks,
        );
        Ok(Self {
            seat,
            projections,
            contract,
            #[cfg(feature = "test-support")]
            observed_completion: None,
            journal,
            actions,
            semantic_baseline: None,
            next_ui_request: 1,
            replayed_author: None,
            next_trace_sequence: 1,
            trace_reinjection: TraceWalks::default(),
            evidence,
            captures: capture::CaptureService::default(),
            build,
        })
    }

    /// Whom an object this call produces belongs to, when the call is a
    /// trace replaying a recorded action. `None` on every ordinary call: the
    /// acting actor is the author.
    pub fn recorded_author(&self) -> Option<&RecordedActor> {
        self.replayed_author.as_ref()
    }

    /// Journal one event at the moment it is recorded, by the window's clock.
    pub fn append_event(&mut self, event: NewEvent) -> WireU64 {
        self.journal.record(event, metrics::wall_clock_ms())
    }

    /// The access lifecycle, the grant and the connections, to read.
    pub fn seat(&self) -> &AccessSeat {
        &self.seat
    }

    /// The contract the gateway serves: what a permission offers.
    pub fn contract(&self) -> &ObserverContract<W, Self> {
        &self.contract
    }

    /// The projection registry, for its capture counters.
    pub fn projections(&self) -> &ProjectionRegistry<W> {
        &self.projections
    }
}

impl<W: GatewayWindow + ?Sized> ControlAccess<W> {
    /// One request on the application thread: the seat's authority check,
    /// re-made at the moment it runs, and then the read or the action itself.
    fn execute_on_ui(
        &mut self,
        app: &mut W,
        request: &UiRequest,
    ) -> Result<UiReadExecution, ControlError> {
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
                return Err(ControlError::known(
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
            return Err(ControlError::known(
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
                    scene.unwrap_or_else(|| capture::unpainted_scene(app, window)),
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
            build: self.build,
        });
        app.set_capture_scene(None);
        if let Some(previous) = previous {
            app.present_capture_window(previous)?;
        }
        result
    }

    /// The frame's gateway service; `repaint` asks the window for another
    /// frame when work is left over.
    pub fn begin_frame(&mut self, app: &mut W, repaint: &dyn Fn()) {
        // A fresh reading, not the frame's `now`: the request budget is timed
        // from the gateway's own start, after the stages before it.
        self.begin_frame_since(app, repaint, instant_now());
    }

    /// [`Self::begin_frame`], timed from `frame_started` rather than from the
    /// call. Production passes the call's own instant; the test seam passes
    /// one far enough back that the frame's request budget is already spent,
    /// which is what a loaded machine's frame prelude does.
    fn begin_frame_since(&mut self, app: &mut W, repaint: &dyn Fn(), frame_started: Instant) {
        self.captures.served = 0;
        self.captures.service_us = 0;
        let door = self.seat.poll_lifecycle();
        self.settle_door(door);
        let statuses_have_more = self.seat.poll_statuses(frame_started);
        let Some(requests) = self.seat.runtime().map(|runtime| runtime.requests.clone()) else {
            self.seat.record_drain(DrainObservation::default());
            if statuses_have_more {
                repaint();
            }
            return;
        };

        self.captures.harvest_rendered(app);
        self.emit_semantic_changes(app);
        // What the waiters spend, the drain does not get to spend again. They
        // are the same work against the same frame, so the ceiling has to be
        // one number: four captures served here plus four admitted below would
        // be eight projection passes in a frame documented to admit four.
        let already_served = self.serve_awaiting_screenshot(app, frame_started);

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
                if self.defer_for_screenshot(&request) {
                    self.captures.awaiting.push_back(request);
                    return;
                }
                if request.window_id.is_some() && request.prepared.dispatch.needs_paint() {
                    let _ = request.response.try_send(Err(ControlError::known(
                        codes::BACKPRESSURE,
                        "native capture queue is full",
                        true,
                    )));
                    return;
                }
                let result = self.execute_on_ui(app, &request);
                let _ = request.response.try_send(result);
                #[cfg(feature = "test-support")]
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
            repaint();
        }
    }

    /// Record the semantic changes since the last frame; with access disabled
    /// nothing runs at all, the journal starts when the human opens the door
    /// and records changes, not the state it found.
    fn emit_semantic_changes(&mut self, app: &W) {
        let Some(mut baseline) = self.semantic_baseline.take() else {
            self.semantic_baseline = Some(SemanticBaseline::capture(app));
            return;
        };
        baseline.emit(app, &mut self.journal, metrics::wall_clock_ms());
        self.semantic_baseline = Some(baseline);
    }
}

impl<W: ?Sized + 'static> ControlAccess<W> {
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
    #[cfg(any(feature = "harness", feature = "test-support"))]
    pub fn configure_scopes(&mut self, scopes: &str) -> Result<(), quantick_gateway::GatewayError> {
        let selectable = self.contract.selectable_permissions();
        self.seat
            .configure_scopes(scopes, selectable.map(|item| &item.id))
    }

    pub fn is_enabled(&self) -> bool {
        self.seat.is_enabled()
    }

    /// Enable observer access with the reviewed defaults. The panel button, the
    /// `QUANTICK_CONTROL_ACCESS` hook and tests all arrive here; there is no
    /// second path to an enabled gateway. `repaint` wakes the window when the
    /// gateway's workers have something for it.
    pub fn enable(&mut self, repaint: impl Fn() + Send + Sync + 'static) {
        self.request_enable(repaint, GatewayOptions::default());
    }

    /// `QUANTICK_CONTROL_ACCESS`: tick the grant it asks for, then enable.
    pub fn open_at_launch(
        &mut self,
        launch: ControlAccessLaunch,
        repaint: impl Fn() + Send + Sync + 'static,
    ) {
        if self.launch_grant(launch) {
            self.enable(repaint);
        }
    }

    /// Tick the grant `launch` asks for, as the panel's checkboxes would;
    /// answers whether access opens.
    pub fn launch_grant(&mut self, launch: ControlAccessLaunch) -> bool {
        if launch == ControlAccessLaunch::Screenshot {
            let ids: Vec<PermissionId> = (self.contract.selectable_permissions())
                .map(|item| item.id.clone())
                .filter(|id| {
                    [EVIDENCE_PERMISSION_ID, SCREENSHOT_PERMISSION_ID].contains(&id.as_str())
                })
                .collect();
            for id in ids {
                self.request_permission(id, true);
            }
        }
        launch != ControlAccessLaunch::Off
    }

    fn request_enable(
        &mut self,
        repaint: impl Fn() + Send + Sync + 'static,
        options: GatewayOptions,
    ) {
        self.seat
            .request_enable(self.contract.clone(), options, repaint);
    }

    /// A checkbox requests precisely one membership edit; launch configuration
    /// keeps its separate normalization rules and permission floors. While
    /// access is on, the edit restarts it under the new grant.
    pub fn request_permission(&mut self, permission: PermissionId, selected: bool) {
        let offered = self
            .contract
            .selectable_permissions()
            .any(|item| item.id == permission);
        let door = self.seat.request_permission(permission, selected, offered);
        self.settle_door(door);
    }

    pub fn request_disable(&mut self) {
        let door = self.seat.request_disable();
        self.settle_door(door);
    }

    /// Revoke one authenticated client: its queued work is refused before
    /// dispatch and its socket is closed. The panel's per-client button and
    /// tests arrive here.
    pub fn revoke(&mut self, connection_id: ConnectionId) {
        self.seat.revoke(connection_id);
        self.prune_frames();
    }

    pub fn shutdown_for_exit(&mut self) {
        let door = self.seat.shutdown_for_exit();
        self.settle_door(door);
    }
}

/// Test-only handles on the gateway, apart from the shipped impl.
#[cfg(feature = "test-support")]
impl<W: ?Sized + 'static> ControlAccess<W> {
    pub fn journal(&self) -> &EventJournal {
        &self.journal
    }

    /// The seat, to put in a state no frame reaches on its own.
    pub fn seat_mut_for_test(&mut self) -> &mut AccessSeat {
        &mut self.seat
    }

    pub fn enable_for_test(
        &mut self,
        repaint: impl Fn() + Send + Sync + 'static,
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
        self.request_enable(repaint, options);
    }

    pub fn enable_for_test_with_limits(
        &mut self,
        repaint: impl Fn() + Send + Sync + 'static,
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
        self.request_enable(repaint, options);
    }

    pub fn disable_for_test(&mut self) {
        self.request_disable();
    }

    pub fn queued_requests_for_test(&self) -> usize {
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

    pub fn descriptor_path_for_test(&self) -> Option<PathBuf> {
        self.seat
            .runtime()
            .map(|runtime| runtime.public.descriptor_path.clone())
    }

    pub fn is_disabled_for_test(&self) -> bool {
        self.seat.is_disabled()
    }

    pub fn connection_ids_for_test(&self) -> Vec<ConnectionId> {
        self.seat.connections().keys().cloned().collect()
    }
}

#[cfg(feature = "test-support")]
impl<W: GatewayWindow + ?Sized> ControlAccess<W> {
    /// One frame whose request budget was spent before the frame service ran,
    /// as a loaded machine's frame prelude spends it. Everything the frame
    /// does after that is the production path, unchanged.
    #[expect(
        clippy::expect_used,
        reason = "a test seam; a clock that cannot reach back one frame is a broken fixture"
    )]
    pub fn begin_frame_over_budget_for_test(&mut self, app: &mut W, repaint: &dyn Fn()) {
        let spent = Duration::from_micros(CONTROL_UI_BUDGET_US + 1);
        let started = instant_now()
            .checked_sub(spent)
            .expect("the monotonic clock reaches back one frame budget");
        self.begin_frame_since(app, repaint, started);
    }
}

// The seams the transport tests stand on, compiled only under `test-support`,
// which the graph guard admits from a `[dev-dependencies]` table alone.
#[cfg(feature = "test-support")]
#[path = "gateway/tests/retry_seams_tests.rs"]
pub mod retry_seams;
#[cfg(test)]
mod tests;
