//! A gateway run with no window behind it: the harness the socket-rule tests
//! drive, so a rule the gateway decides is proved where it is decided.
//!
//! It serves an [`ObserverContract`] whose only snapshot module is the
//! system scope, over a host that holds only a counter, with one action that
//! counts ([`COUNT_CAPABILITY_ID`]). The test thread plays the application
//! thread: [`TestGateway::frame`] drains the request queue with only the
//! deadline and start arbitration of `shell-runtime`'s frame drain — not its grant,
//! scope, revocation or instance re-checks, which are the application's to
//! prove — then runs the counting action, or [`PreparedDispatch::execute_ui`]
//! against a port that reads only the system scope and the event journal.
//! Nothing is served between frames, so a test can leave a request queued,
//! late or unanswered at will.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, bounded};
use quantick_control::envelope::{ActorContext, ResponseEnvelope, ResponseOutcome};
use quantick_control::error::{ControlError, codes};
use quantick_control::id::{
    ConnectionId, InstanceId, ModuleId, PermissionId, ProfileId, SnapshotScopeId,
};
use quantick_control::registry::ModuleDescriptor;
use quantick_control::system::{BuildIdentity, BuiltBy};
use quantick_control::wire::WireU64;
use quantick_control_handlers::observer::{
    DeferredActionResult, ObserverContract, PreparedDispatch, UiReadExecution, UiReadPort,
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::admission::known_error;
use quantick_control_host::authority::{
    COCKPIT_PERMISSION_ID, COCKPIT_PERMISSIONS, COCKPIT_PROFILE_ID, DURABLE, EmptyInput, Spec,
    spec_descriptor,
};
use quantick_control_host::clock::HostClock;
use quantick_control_host::events::{EventsReadInput, read_page};
use quantick_control_host::evidence::EvidenceStore;
use quantick_control_host::gateway_limits::GatewayLimits;
use quantick_control_host::journal::{EventJournal, EventPage, NewEvent};
use quantick_control_host::projection::{ProjectionRegistry, SnapshotCapture};
use quantick_control_local::client::{ConnectOptions, LocalClient, discover_in};
use quantick_control_wire::chart::{ChartWindowInput, ChartWindowPage};
use quantick_control_wire::evidence::{EvidenceCapture, EvidenceCaptureInput};
use quantick_gateway::{
    ConnectionStatus, GatewayOptions, GatewayRuntime, GatewayStart, LifecycleEvent,
    ProcessIdentity, UiRequest, drain_bounded_since,
};

/// How long a test waits for another thread to reach a state. A fixed number
/// of short sleeps is not a clock: on a loaded machine the iterations run out
/// long before the work they are waiting for had its chance, and the wait then
/// reports a defect where there is only contention.
pub const GATEWAY_TEST_WAIT: Duration = Duration::from_secs(30);

/// The window this harness stands in for: the only snapshot module docked
/// reads the build, not the host, and the one action counts its runs here.
#[derive(Default)]
pub struct TestHost {
    acted: usize,
}

/// The access side the counting action is handed; it journals nothing.
pub struct TestAccess;

/// The one action docked: a cockpit write that accepts an idempotency key
/// and counts each time it ran, so a retry rule is proved by how often the
/// host changed.
pub const COUNT_CAPABILITY_ID: &str = "tally.count";

fn count(
    host: &mut TestHost,
    _: &mut TestAccess,
    _: &ActorContext,
    _: &serde_json::Value,
) -> Result<serde_json::Value, ControlError> {
    host.acted += 1;
    Ok(serde_json::json!({}))
}

fn counting_actions() -> ActionRegistry<TestHost, TestAccess> {
    let mut actions = ActionRegistry::new();
    let descriptor = spec_descriptor::<EmptyInput, EmptyInput>(&Spec {
        id: COUNT_CAPABILITY_ID,
        module: "tally",
        title: "Count",
        description: "Counts one more run.",
        permissions: COCKPIT_PERMISSIONS,
        stale_input_safety: Some("a count reads no input, so none can be stale"),
        posture: DURABLE,
        pagination: None,
    });
    actions
        .register(
            descriptor,
            count,
            quantick_control_host::actions::ReplayTrace::Recorded,
        )
        .expect("the action docks");
    actions
}

struct TestBuild;

impl BuiltBy for TestBuild {
    const BUILD: BuildIdentity = BuildIdentity {
        application_version: env!("CARGO_PKG_VERSION"),
        git_commit: None,
    };
}

/// A clock that never moves: the capture stamps a fixed instant and its
/// budget never runs out.
struct FixedClock;

impl HostClock for FixedClock {
    fn unix_ms(&self) -> i64 {
        1_700_000_000_000
    }

    fn monotonic(&self) -> Duration {
        Duration::ZERO
    }
}

/// The read side of the application thread, reduced to what this harness
/// serves: snapshots of the system scope and pages of the event journal.
struct TestUi<'a> {
    host: &'a TestHost,
    projections: &'a mut ProjectionRegistry<TestHost>,
    journal: &'a EventJournal,
    instance_id: &'a InstanceId,
}

impl UiReadPort for TestUi<'_> {
    fn snapshot(&mut self, scopes: &[SnapshotScopeId]) -> Result<SnapshotCapture, ControlError> {
        self.projections
            .capture(self.host, self.instance_id, scopes)
    }

    fn window_id(&self) -> Option<WireU64> {
        None
    }

    fn chart(
        &self,
        _input: &ChartWindowInput,
        _canonical_query: &serde_json::Value,
    ) -> Result<ChartWindowPage, ControlError> {
        Err(unavailable("the gateway harness has no chart"))
    }

    fn events(&self, input: &EventsReadInput, timed_out: bool) -> Result<EventPage, ControlError> {
        read_page(
            self.journal,
            self.instance_id,
            input.cursor.as_ref(),
            input.start,
            input.limit,
            timed_out,
        )
    }

    fn evidence(
        &mut self,
        _input: &EvidenceCaptureInput,
        _source_scopes: BTreeSet<PermissionId>,
    ) -> Result<EvidenceCapture, ControlError> {
        Err(unavailable("the gateway harness has no evidence"))
    }
}

fn unavailable(message: &str) -> ControlError {
    known_error(codes::CAPABILITY_UNAVAILABLE, message, false)
}

/// The limits a test starts the gateway with: the reviewed defaults, with
/// the request queue this test wants.
pub fn queue_of(request_queue_capacity: usize) -> GatewayLimits {
    GatewayLimits {
        request_queue_capacity,
        ..GatewayLimits::default()
    }
}

/// One running gateway, its scratch discovery directory, and the
/// application-thread side the test drives by hand.
pub struct TestGateway {
    directory: PathBuf,
    descriptor_path: PathBuf,
    runtime: Option<GatewayRuntime>,
    lifecycle: Receiver<LifecycleEvent>,
    host: TestHost,
    actions: Arc<ActionRegistry<TestHost, TestAccess>>,
    projections: ProjectionRegistry<TestHost>,
    journal: EventJournal,
    instance_id: InstanceId,
    connections: BTreeSet<ConnectionId>,
    served: usize,
}

impl TestGateway {
    /// Start a gateway with these limits and wait for it to publish.
    pub fn start(name: &str, limits: GatewayLimits) -> Self {
        Self::start_with(
            name,
            GatewayOptions {
                limits,
                ..GatewayOptions::default()
            },
        )
    }

    /// [`Self::start`] with every option named; the descriptor directory is
    /// always the harness's own.
    pub fn start_with(name: &str, options: GatewayOptions) -> Self {
        Self::launch(name, options, false)
    }

    /// [`Self::start`] with the cockpit ceiling and grant, so a
    /// [`cockpit_options`] client may run the counting action.
    pub fn start_cockpit(name: &str, limits: GatewayLimits) -> Self {
        let options = GatewayOptions {
            limits,
            ..GatewayOptions::default()
        };
        Self::launch(name, options, true)
    }

    fn launch(name: &str, mut options: GatewayOptions, cockpit: bool) -> Self {
        let directory = test_directory(name);
        options.descriptor_directory = Some(directory.clone());
        let mut projections = ProjectionRegistry::<TestHost>::new(Arc::new(FixedClock));
        quantick_control_host::system::register::<TestHost, TestBuild>(&mut projections)
            .expect("the system module docks");
        // The read capabilities name these modules as their owners; they
        // dock with no scope, so nothing reads them.
        for id in ["chart", "interaction", "health", "scene", "tally"] {
            projections
                .register_module(
                    ModuleDescriptor {
                        id: ModuleId::new(id).expect("static module ID is valid"),
                        title: id.to_owned(),
                        description: id.to_owned(),
                    },
                    |_: &TestHost| 0_u64,
                )
                .expect("the module docks");
        }
        let actions = Arc::new(counting_actions());
        let contract = ObserverContract::<TestHost, TestAccess>::new(
            &projections,
            Arc::clone(&actions),
            EvidenceStore::new(),
            TestBuild::BUILD,
        )
        .expect("the test contract builds");
        let identity = ProcessIdentity::generate().expect("process identity is generated");
        let instance_id = identity.instance_id.clone();
        let (journal, journal_ticks) = EventJournal::new();
        let mut granted_scopes = contract.default_grant();
        let ceiling = if cockpit {
            granted_scopes.insert(PermissionId::new(COCKPIT_PERMISSION_ID).unwrap());
            COCKPIT_PROFILE_ID
        } else {
            "observer"
        };
        let start = GatewayStart {
            identity,
            build: TestBuild::BUILD,
            profile_ceiling: ProfileId::new(ceiling).expect("static profile ID is valid"),
            granted_scopes,
            grant_generation: 1,
            options,
            cancellation: Arc::new(AtomicBool::new(false)),
            journal_signal: journal.signal(),
            journal_ticks,
        };
        let (lifecycle_tx, lifecycle) = bounded(8);
        quantick_gateway::spawn(start, Arc::new(contract), lifecycle_tx, || {})
            .expect("the gateway thread starts");
        let runtime = match lifecycle.recv_timeout(GATEWAY_TEST_WAIT) {
            Ok(LifecycleEvent::Started { runtime, .. }) => runtime,
            Ok(LifecycleEvent::Failed { message, .. }) => panic!("the gateway failed: {message}"),
            Ok(LifecycleEvent::Stopped { .. }) => panic!("the gateway stopped before starting"),
            Err(error) => {
                panic!(
                    "test gateway did not publish discovery within {GATEWAY_TEST_WAIT:?}: {error}"
                )
            }
        };
        Self {
            directory,
            descriptor_path: runtime.public.descriptor_path.clone(),
            runtime: Some(runtime),
            lifecycle,
            host: TestHost::default(),
            actions,
            projections,
            journal,
            instance_id,
            connections: BTreeSet::new(),
            served: 0,
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn descriptor_path(&self) -> &Path {
        &self.descriptor_path
    }

    /// The descriptor the gateway published, as a client would read it.
    pub fn descriptor(&self) -> quantick_control::descriptor::InstanceDescriptor {
        serde_json::from_slice(&std::fs::read(&self.descriptor_path).unwrap()).unwrap()
    }

    /// A client of this gateway, found through its discovery directory.
    pub fn connect(&self) -> LocalClient {
        discover_in(&self.directory, &observer_options())
            .unwrap()
            .select(None)
            .unwrap()
    }

    fn runtime(&self) -> &GatewayRuntime {
        self.runtime.as_ref().expect("the gateway is running")
    }

    /// Requests waiting for the application thread.
    pub fn queued(&self) -> usize {
        self.runtime
            .as_ref()
            .map_or(0, |runtime| runtime.requests.len())
    }

    /// Requests this harness has run on its application thread.
    pub fn served(&self) -> usize {
        self.served
    }

    /// How many times the counting action ran.
    pub fn acted(&self) -> usize {
        self.host.acted
    }

    /// Record one event in the journal the gateway's parked waits watch,
    /// as the window's frame emitter does: its signal wakes them.
    pub fn append_event(&mut self, event: NewEvent) {
        self.journal.record(event, FixedClock.unix_ms());
    }

    /// A cockpit client of this gateway, found through its discovery
    /// directory.
    pub fn connect_cockpit(&self) -> LocalClient {
        discover_in(&self.directory, &cockpit_options())
            .unwrap()
            .select(None)
            .unwrap()
    }

    /// One application frame: connection statuses, then a bounded drain of
    /// the request queue.
    pub fn frame(&mut self) {
        self.poll_statuses();
        let Some(requests) = self
            .runtime
            .as_ref()
            .map(|runtime| runtime.requests.clone())
        else {
            return;
        };
        drain_bounded_since(&requests, Instant::now(), 0, |request| {
            let result = self.serve(&request);
            let _ = request.response.try_send(result);
        });
    }

    fn serve(&mut self, request: &UiRequest) -> Result<UiReadExecution, ControlError> {
        if request.deadline <= Instant::now() || !request.started.try_start() {
            return Err(request.started.interrupted(codes::TIMEOUT, false));
        }
        self.served += 1;
        if let PreparedDispatch::Action(action) = &request.prepared.dispatch {
            let docked = (self.actions)
                .lookup(action.capability_id.as_str(), action.capability_version)
                .ok_or_else(|| unavailable("the harness docks only the counting action"))?;
            let actor = (request.actor.as_deref())
                .ok_or_else(|| unavailable("an action arrived without its actor"))?;
            let result = (docked.handler)(&mut self.host, &mut TestAccess, actor, &action.input)?;
            return Ok(Box::new(DeferredActionResult(result)));
        }
        request.prepared.dispatch.execute_ui(&mut TestUi {
            host: &self.host,
            projections: &mut self.projections,
            journal: &self.journal,
            instance_id: &self.instance_id,
        })
    }

    fn poll_statuses(&mut self) {
        let Some(statuses) = self
            .runtime
            .as_ref()
            .map(|runtime| runtime.statuses.clone())
        else {
            return;
        };
        while let Ok(status) = statuses.try_recv() {
            match status {
                ConnectionStatus::Connected(client) => {
                    self.connections.insert(client.connection_id);
                }
                ConnectionStatus::Disconnected(connection_id) => {
                    self.connections.remove(&connection_id);
                }
                ConnectionStatus::Requested { .. } => {}
            }
        }
    }

    /// The connections the gateway has reported and not yet closed.
    pub fn connection_ids(&mut self) -> Vec<ConnectionId> {
        self.poll_statuses();
        self.connections.iter().cloned().collect()
    }

    /// Wait until the gateway reports exactly `expected` open connections.
    pub fn wait_for_connections(&mut self, expected: usize) -> Vec<ConnectionId> {
        let deadline = Instant::now() + GATEWAY_TEST_WAIT;
        loop {
            let ids = self.connection_ids();
            if ids.len() == expected {
                return ids;
            }
            assert!(
                Instant::now() < deadline,
                "the gateway did not report {expected} connections within {GATEWAY_TEST_WAIT:?} \
                 (reported {})",
                ids.len()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn revoke(&self, connection_id: ConnectionId) {
        self.runtime().revoke(connection_id);
    }

    pub fn wait_for_queued(&self, expected: usize) {
        self.wait_for_queue_depth(&format!("reach {expected}"), |queued| queued == expected);
    }

    /// [`Self::wait_for_queued`] for a caller that only needs the requests
    /// to have arrived, not to be the only ones there. It does not tolerate
    /// the queue shrinking under the caller: the response worker answers a
    /// request that missed its deadline without any frame running.
    pub fn wait_for_at_least_queued(&self, expected: usize) {
        self.wait_for_queue_depth(&format!("reach {expected} or more"), |queued| {
            queued >= expected
        });
    }

    fn wait_for_queue_depth(&self, wanted: &str, reached: impl Fn(usize) -> bool) {
        let deadline = Instant::now() + GATEWAY_TEST_WAIT;
        loop {
            let queued = self.queued();
            if reached(queued) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "gateway request queue did not {wanted} within {GATEWAY_TEST_WAIT:?} (queued {queued})"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Run frames until the request queue is empty. What a caller asserts by
    /// calling this is that frames drain the queue — the socket thread never
    /// does — so how many frames the budget needed is reported only when the
    /// wait gives up.
    pub fn drain(&mut self) {
        let deadline = Instant::now() + GATEWAY_TEST_WAIT;
        let mut frames = 0;
        loop {
            self.frame();
            frames += 1;
            if self.queued() == 0 {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "application frames did not drain the queued gateway requests within \
                 {GATEWAY_TEST_WAIT:?} ({frames} frames)"
            );
        }
    }

    /// Run frames until `client` has a reply to read, and read it.
    pub fn serve_until_reply(&mut self, client: &mut LocalClient) -> Option<ResponseEnvelope> {
        let deadline = Instant::now() + GATEWAY_TEST_WAIT;
        while Instant::now() < deadline {
            self.frame();
            if client.reply_pending(Duration::from_millis(5)) {
                return Some(client.read().unwrap());
            }
        }
        None
    }

    /// Shut the gateway down and wait for it to report that it stopped.
    pub fn shutdown(&mut self) {
        let Some(runtime) = self.runtime.take() else {
            return;
        };
        runtime.request_shutdown();
        let deadline = Instant::now() + GATEWAY_TEST_WAIT;
        loop {
            match self.lifecycle.recv_timeout(Duration::from_millis(5)) {
                Ok(LifecycleEvent::Stopped { .. } | LifecycleEvent::Failed { .. }) => return,
                Ok(LifecycleEvent::Started { .. }) | Err(_) => {}
            }
            assert!(
                Instant::now() < deadline,
                "test gateway did not stop cleanly within {GATEWAY_TEST_WAIT:?}"
            );
        }
    }
}

impl Drop for TestGateway {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.request_shutdown();
            let _ = self.lifecycle.recv_timeout(GATEWAY_TEST_WAIT);
        }
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

/// A discovery directory of this test's own, **not created**: the gateway
/// makes its own instances directory, and one that already exists is a
/// different starting state.
fn test_directory(name: &str) -> PathBuf {
    static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(1);
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "gateway-{name}-{}-{}",
        std::process::id(),
        NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
    ))
}

pub fn observer_scopes() -> BTreeSet<PermissionId> {
    ["observe", "observe.system", "observe.events"]
        .into_iter()
        .map(|id| PermissionId::new(id).unwrap())
        .collect()
}

pub fn observer_options() -> ConnectOptions {
    ConnectOptions::observer(
        "quantick gateway test",
        env!("CARGO_PKG_VERSION"),
        observer_scopes(),
    )
}

/// The observer's scopes plus the cockpit's, under the cockpit profile.
pub fn cockpit_options() -> ConnectOptions {
    let mut scopes = observer_scopes();
    scopes.insert(PermissionId::new(COCKPIT_PERMISSION_ID).unwrap());
    ConnectOptions::for_profile(
        COCKPIT_PROFILE_ID,
        "quantick gateway test",
        env!("CARGO_PKG_VERSION"),
        scopes,
    )
}

/// Wait one interval of the connection's request rate limit before a retry,
/// so a retry loop is never answered by the limiter instead of the refusal it
/// was waiting out. Derived from the limit.
pub fn pause_one_request_interval() {
    let per_second = quantick_control::limits::CONTROL_CLIENT_RATE_PER_SECOND;
    std::thread::sleep(Duration::from_secs(1) / per_second);
}

pub fn response_error(response: &ResponseEnvelope) -> &ControlError {
    match &response.outcome {
        ResponseOutcome::Failure { error } => error,
        ResponseOutcome::Success { .. } => panic!("expected a structured gateway failure"),
    }
}

pub fn success_result(response: &ResponseEnvelope) -> serde_json::Value {
    match &response.outcome {
        ResponseOutcome::Success { result } => result.clone(),
        ResponseOutcome::Failure { error } => panic!("expected a success: {error:?}"),
    }
}

pub fn is_success(response: &ResponseEnvelope) -> bool {
    matches!(response.outcome, ResponseOutcome::Success { .. })
}
