//! The seat's decisions against its own channels: no window, no socket, no
//! gateway thread. Every transition that ends access is a test of its own and
//! proves it answers [`Door::Closed`], the holder's cue to drop the evidence and
//! the semantic baseline; each lifecycle race arrives on the channel itself.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};
use quantick_control::envelope::RequestEnvelope;
use quantick_control::error::codes;
use quantick_control::id::ModuleId;
use quantick_control::id::{
    CapabilityId, ConnectionId, InstanceId, PermissionId, ProfileId, RequestId,
};
use quantick_control::registry::ModuleDescriptor;
use quantick_control::system::BuildIdentity;
use quantick_control_handlers::observer::ObserverContract;
use quantick_control_handlers::observer::{PreparedAction, PreparedDispatch, PreparedRequest};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::evidence::EvidenceStore;
use quantick_control_host::journal::EventJournal;
use quantick_control_host::projection::ProjectionRegistry;
use quantick_control_host::rate::TokenBucket;
use serde_json::Value;

use super::{AccessSeat, AccessState, Door, EXIT_SHUTDOWN_TIMEOUT_MS};
use crate::{
    ConnectedClient, ConnectionStatus, GatewayCommand, GatewayPublicInfo, GatewayRuntime,
    LifecycleEvent, UiRequest,
};

const BUILD: BuildIdentity = BuildIdentity {
    application_version: "0.0.0",
    git_commit: None,
};

fn chart() -> PermissionId {
    PermissionId::new("observe.chart").unwrap()
}

/// A seat with a process identity, granting `observe.chart`, with no gateway.
fn seat() -> AccessSeat {
    let (journal, ticks) = EventJournal::new();
    AccessSeat::new(BTreeSet::from([chart()]), BUILD, journal.signal(), ticks)
}

/// The far ends of a gateway that never ran: what the seat sends it, and
/// where the test speaks for it.
struct FakeGateway {
    commands: Receiver<GatewayCommand>,
    statuses: Sender<ConnectionStatus>,
    _requests: Sender<UiRequest>,
}

fn runtime(generation: u64) -> (GatewayRuntime, FakeGateway) {
    let (requests_tx, requests) = bounded(4);
    let (statuses_tx, statuses) = bounded(4);
    let (commands, commands_rx) = bounded(4);
    let runtime = GatewayRuntime {
        grant_generation: generation,
        requests,
        statuses,
        commands,
        cancellation: Arc::new(AtomicBool::new(false)),
        public: GatewayPublicInfo {
            instance_id: InstanceId::from_bytes([1; 16]),
            port: 0,
            descriptor_path: PathBuf::new(),
            published_at_unix_ms: 0,
        },
    };
    let gateway = FakeGateway {
        commands: commands_rx,
        statuses: statuses_tx,
        _requests: requests_tx,
    };
    (runtime, gateway)
}

/// A seat whose enable of `generation` is still pending.
fn enabling(generation: u64) -> AccessSeat {
    let mut seat = seat();
    seat.grant_generation = generation;
    seat.state = AccessState::Enabling;
    seat.active_cancellation = Some(Arc::new(AtomicBool::new(false)));
    seat
}

/// A seat enabled at generation 1, as the `Started` it was waiting for leaves it.
fn enabled() -> (AccessSeat, FakeGateway) {
    let mut seat = enabling(1);
    let (runtime, gateway) = runtime(1);
    seat.lifecycle_tx
        .send(LifecycleEvent::Started {
            generation: 1,
            runtime,
        })
        .unwrap();
    assert_eq!(seat.poll_lifecycle(), Door::Open, "a start opens the door");
    assert!(seat.is_enabled());
    (seat, gateway)
}

fn connection(byte: u8) -> ConnectionId {
    ConnectionId::from_bytes([byte; 16])
}

fn connect(seat: &mut AccessSeat, id: &ConnectionId) {
    seat.connections.insert(
        id.clone(),
        ConnectedClient {
            connection_id: id.clone(),
            client_name: "Seat fixture".to_owned(),
            connected_at_unix_ms: 0,
            requested_profile: ProfileId::new("observer").unwrap(),
            effective_profile: ProfileId::new("observer").unwrap(),
            effective_scopes: BTreeSet::from([chart()]),
            last_request_at_unix_ms: None,
        },
    );
}

/// One queued action of `connection` under `generation`, naming this seat's
/// instance and needing `observe.chart`.
fn request(seat: &AccessSeat, connection: &ConnectionId, generation: u64) -> UiRequest {
    let capability = CapabilityId::new("chart.read").unwrap();
    let (response, _) = bounded(1);
    UiRequest {
        window_id: None,
        prepared: PreparedRequest {
            envelope: RequestEnvelope {
                protocol_version: 1,
                request_id: RequestId::new("seat-1").unwrap(),
                instance_id: seat.identity().unwrap().instance_id.clone(),
                capability_id: capability.clone(),
                capability_version: 1,
                expected_revisions: Vec::new(),
                idempotency_key: None,
                dry_run: false,
                reason: None,
                payload: Value::Null,
            },
            required_permissions: BTreeSet::from([chart()]),
            dispatch: PreparedDispatch::Action(PreparedAction {
                capability_id: capability,
                capability_version: 1,
                input: Value::Null,
            }),
        },
        actor: None,
        connection_id: connection.clone(),
        grant_generation: generation,
        deadline: Instant::now() + Duration::from_secs(5),
        started: Arc::default(),
        response,
    }
}

fn refusal(seat: &AccessSeat, request: &UiRequest) -> String {
    seat.admit(request)
        .map(|_| ())
        .unwrap_err()
        .code
        .as_str()
        .to_owned()
}

#[test]
fn admit_refuses_each_lost_authority_with_its_own_code() {
    let (mut seat, _gateway) = enabled();
    let alice = connection(7);
    let revoked = connection(9);
    seat.revoked_connections.insert(revoked.clone());
    let mut foreign = request(&seat, &alice, 1);
    foreign.prepared.envelope.instance_id = InstanceId::from_bytes([2; 16]);
    let mut wider = request(&seat, &alice, 1);
    wider
        .prepared
        .required_permissions
        .insert(PermissionId::new("observe.events").unwrap());
    let rows = [
        (
            "older generation",
            request(&seat, &alice, 0),
            codes::PERMISSION_DENIED,
        ),
        (
            "revoked connection",
            request(&seat, &revoked, 1),
            codes::PERMISSION_DENIED,
        ),
        ("another instance", foreign, codes::INSTANCE_GONE),
        ("scope removed", wider, codes::SCOPE_DENIED),
    ];
    for (row, request, code) in &rows {
        assert_eq!(refusal(&seat, request), *code, "{row}");
    }
    let current = request(&seat, &alice, 1);
    let instance = seat.identity().unwrap().instance_id.clone();
    assert_eq!(
        seat.admit(&current).ok(),
        Some(instance),
        "a current request is admitted"
    );
    seat.identity = None;
    assert_eq!(
        refusal(&seat, &current),
        codes::INSTANCE_GONE,
        "no identity, no instance to run on"
    );
}

#[test]
fn disable_closes_the_door_and_refuses_what_its_clients_queued() {
    let (mut seat, gateway) = enabled();
    let alice = connection(7);
    connect(&mut seat, &alice);
    let queued = request(&seat, &alice, 1);
    assert_eq!(seat.request_disable(), Door::Closed);
    assert!(matches!(seat.state, AccessState::Disabling(Some(_))));
    assert_eq!(seat.grant_generation, 2);
    assert!(seat.connections.is_empty());
    assert!(seat.is_revoked(&alice));
    assert!(matches!(
        gateway.commands.try_recv(),
        Ok(GatewayCommand::Shutdown)
    ));
    assert_eq!(refusal(&seat, &queued), codes::PERMISSION_DENIED);
}

#[test]
fn cancelling_a_pending_enable_closes_the_door() {
    let mut seat = enabling(1);
    let cancellation = Arc::clone(seat.active_cancellation.as_ref().unwrap());
    assert_eq!(seat.request_disable(), Door::Closed);
    assert!(
        cancellation.load(Ordering::Acquire),
        "the starting gateway is told to stop"
    );
    assert!(matches!(seat.state, AccessState::Disabling(None)));
}

#[test]
fn revoke_refuses_the_clients_queued_work_and_leaves_the_door_open() {
    let (mut seat, gateway) = enabled();
    let (alice, bob) = (connection(7), connection(8));
    connect(&mut seat, &alice);
    connect(&mut seat, &bob);
    let alices = request(&seat, &alice, 1);
    let bobs = request(&seat, &bob, 1);
    seat.revoke(alice.clone());
    assert!(matches!(
        gateway.commands.try_recv(),
        Ok(GatewayCommand::Revoke(id)) if id == alice
    ));
    assert!(
        gateway.commands.try_recv().is_err(),
        "one revoke sends one command"
    );
    assert_eq!(refusal(&seat, &alices), codes::PERMISSION_DENIED);
    assert!(
        seat.admit(&bobs).is_ok(),
        "the other client keeps its authority"
    );
    assert!(seat.is_enabled());
    assert_eq!(seat.connections.keys().collect::<Vec<_>>(), [&bob]);
}

#[test]
fn a_revoked_connection_stays_revoked_when_its_socket_closes() {
    // Revoking closes the socket, so the disconnect it causes lands on the
    // same frame as any request the revoked client had already queued.
    // Statuses are polled before the drain, so lifting the revocation here
    // would let that request act. Connection IDs are random per connection:
    // no later client can inherit the one kept.
    let (mut seat, gateway) = enabled();
    let alice = connection(7);
    connect(&mut seat, &alice);
    seat.notification_limits
        .insert(alice.clone(), TokenBucket::notifications(Instant::now()));
    let queued = request(&seat, &alice, 1);
    seat.revoke(alice.clone());
    gateway
        .statuses
        .send(ConnectionStatus::Disconnected(alice.clone()))
        .unwrap();
    assert!(
        !seat.poll_statuses(Instant::now()),
        "the one status was read"
    );
    assert!(
        seat.is_revoked(&alice),
        "the revocation outlives the disconnect it caused"
    );
    assert!(
        seat.notification_limits.is_empty(),
        "the client's budget goes with it"
    );
    assert_eq!(refusal(&seat, &queued), codes::PERMISSION_DENIED);
    assert!(seat.is_enabled(), "one socket closing leaves the door open");
}

#[test]
fn a_failed_start_of_this_generation_closes_the_door() {
    let mut seat = enabling(1);
    seat.lifecycle_tx
        .send(LifecycleEvent::Failed {
            generation: 1,
            message: "port taken".to_owned(),
        })
        .unwrap();
    assert_eq!(seat.poll_lifecycle(), Door::Closed);
    assert!(seat.is_disabled());
    assert!(seat.active_cancellation.is_none());
    assert_eq!(seat.notice(), Some("port taken"));
}

#[test]
fn an_older_failure_settles_a_cancelled_enable() {
    let mut seat = enabling(1);
    assert_eq!(seat.request_disable(), Door::Closed);
    seat.lifecycle_tx
        .send(LifecycleEvent::Failed {
            generation: 1,
            message: "port taken".to_owned(),
        })
        .unwrap();
    assert_eq!(seat.poll_lifecycle(), Door::Closed);
    assert!(seat.is_disabled());
    assert!(
        seat.notice()
            .is_some_and(|notice| notice.starts_with("Local observer access remained off"))
    );
}

#[test]
fn an_older_failure_leaves_a_newer_enable_alone() {
    let mut seat = enabling(2);
    seat.lifecycle_tx
        .send(LifecycleEvent::Failed {
            generation: 1,
            message: "port taken".to_owned(),
        })
        .unwrap();
    assert_eq!(seat.poll_lifecycle(), Door::Open);
    assert!(matches!(seat.state, AccessState::Enabling));
    assert!(seat.active_cancellation.is_some());
}

#[test]
fn an_older_start_is_shut_down_and_leaves_the_newer_enable_alone() {
    let mut seat = enabling(2);
    let (stale, gateway) = runtime(1);
    seat.lifecycle_tx
        .send(LifecycleEvent::Started {
            generation: 1,
            runtime: stale,
        })
        .unwrap();
    assert_eq!(seat.poll_lifecycle(), Door::Open);
    assert!(matches!(seat.state, AccessState::Enabling));
    assert!(matches!(
        gateway.commands.try_recv(),
        Ok(GatewayCommand::Shutdown)
    ));
}

#[test]
fn the_requested_stop_closes_the_door_and_forgets_revocations() {
    let (mut seat, _gateway) = enabled();
    let alice = connection(7);
    connect(&mut seat, &alice);
    assert_eq!(seat.request_disable(), Door::Closed);
    seat.lifecycle_tx
        .send(LifecycleEvent::Stopped { generation: 1 })
        .unwrap();
    assert_eq!(seat.poll_lifecycle(), Door::Closed);
    assert!(seat.is_disabled());
    assert!(
        !seat.is_revoked(&alice),
        "a stopped gateway's revocations go with it"
    );
    assert_eq!(
        seat.notice(),
        Some("Local observer access is off and discovery was removed.")
    );
}

#[test]
fn an_unexpected_stop_closes_the_door() {
    let (mut seat, _gateway) = enabled();
    let alice = connection(7);
    connect(&mut seat, &alice);
    seat.lifecycle_tx
        .send(LifecycleEvent::Stopped { generation: 1 })
        .unwrap();
    assert_eq!(seat.poll_lifecycle(), Door::Closed);
    assert!(seat.is_disabled());
    assert!(seat.connections.is_empty());
    assert_eq!(
        seat.notice(),
        Some("The local gateway stopped unexpectedly; observer access is off.")
    );
}

#[test]
fn an_older_stop_leaves_the_newer_gateway_running() {
    let mut seat = enabling(2);
    let (runtime, _gateway) = runtime(2);
    seat.lifecycle_tx
        .send(LifecycleEvent::Started {
            generation: 2,
            runtime,
        })
        .unwrap();
    seat.lifecycle_tx
        .send(LifecycleEvent::Stopped { generation: 1 })
        .unwrap();
    assert_eq!(seat.poll_lifecycle(), Door::Open);
    assert!(
        seat.is_enabled(),
        "an older run's cleanup cannot end the newer one"
    );
}

#[test]
fn exit_with_access_disabled_closes_the_door_at_once() {
    // The default state: no gateway thread exists, none will report, and
    // the application's exit must not wait for one.
    let mut seat = seat();
    let started = Instant::now();
    assert_eq!(seat.shutdown_for_exit(), Door::Closed);
    assert!(
        started.elapsed() < Duration::from_millis(EXIT_SHUTDOWN_TIMEOUT_MS / 4),
        "a disabled gateway returned at once, not after the exit timeout"
    );
}

#[test]
fn exit_with_a_running_gateway_stops_it_and_waits_for_the_stop() {
    let (mut seat, gateway) = enabled();
    seat.lifecycle_tx
        .send(LifecycleEvent::Stopped { generation: 1 })
        .unwrap();
    assert_eq!(seat.shutdown_for_exit(), Door::Closed);
    assert!(matches!(
        gateway.commands.try_recv(),
        Ok(GatewayCommand::Shutdown)
    ));
    assert!(seat.is_disabled());
}

#[test]
fn dropping_the_seat_stops_its_gateway() {
    let (seat, gateway) = enabled();
    drop(seat);
    assert!(matches!(
        gateway.commands.try_recv(),
        Ok(GatewayCommand::Shutdown)
    ));
}

#[test]
fn permission_edits_wait_out_a_transition() {
    let mut seat = seat();
    let initial = seat.scopes().clone();
    for phase in [AccessState::Enabling, AccessState::Disabling(None)] {
        seat.state = phase;
        assert_eq!(seat.request_permission(chart(), false, true), Door::Open);
        assert_eq!(
            seat.scopes(),
            &initial,
            "a grant mid-transition cannot change"
        );
    }
    seat.state = AccessState::Disabled;
    seat.configured_scopes.clear();
    assert_eq!(seat.request_permission(chart(), true, true), Door::Open);
    assert_eq!(
        seat.scopes(),
        &BTreeSet::from([chart()]),
        "an edit inserts no floors"
    );
    let unknown = PermissionId::new("unknown.permission").unwrap();
    assert_eq!(seat.request_permission(unknown, true, false), Door::Open);
    assert_eq!(
        seat.scopes(),
        &BTreeSet::from([chart()]),
        "only an offered permission"
    );
    assert_eq!(seat.request_permission(chart(), false, true), Door::Open);
    assert!(seat.scopes().is_empty());
}

/// What a real start leaves behind, over an empty contract and a private
/// descriptor directory.
fn opener(directory: PathBuf) -> super::Opener {
    let mut projections = ProjectionRegistry::new(Arc::new(FixedClock));
    for name in ["chart", "interaction", "health", "scene"] {
        let descriptor = ModuleDescriptor {
            id: ModuleId::new(name).unwrap(),
            title: name.to_owned(),
            description: name.to_owned(),
        };
        projections
            .register_module(descriptor, |_: &()| 0_u64)
            .unwrap();
    }
    let contract: ObserverContract<(), ()> = ObserverContract::new(
        &projections,
        Arc::new(ActionRegistry::new()),
        EvidenceStore::new(),
        BUILD,
    )
    .unwrap();
    super::Opener {
        contract: Arc::new(contract),
        options: crate::GatewayOptions {
            descriptor_directory: Some(directory),
            ..crate::GatewayOptions::default()
        },
        wake: Arc::new(|| {}),
    }
}

struct FixedClock;
impl quantick_control_host::clock::HostClock for FixedClock {
    fn unix_ms(&self) -> i64 {
        0
    }
    fn monotonic(&self) -> Duration {
        Duration::ZERO
    }
}

#[test]
fn a_grant_edit_while_on_restarts_access_under_the_new_grant() {
    let directory = crate::scratch::ScratchDir::new("seat-reopen");
    let (mut seat, gateway) = enabled();
    seat.last_opener = Some(opener(directory.join("instances")));
    let alice = connection(7);
    connect(&mut seat, &alice);
    let queued = request(&seat, &alice, 1);
    assert_eq!(
        seat.request_permission(chart(), true, true),
        Door::Open,
        "an edit that changes nothing leaves access alone"
    );
    assert!(seat.is_enabled());
    assert_eq!(seat.request_permission(chart(), false, true), Door::Closed);
    assert!(seat.scopes().is_empty());
    assert!(seat.is_revoked(&alice), "every client reconnects");
    assert!(
        seat.admit(&queued).is_err(),
        "nothing queued under the old grant runs"
    );
    assert!(matches!(
        gateway.commands.try_recv(),
        Ok(GatewayCommand::Shutdown)
    ));
    seat.lifecycle_tx
        .send(LifecycleEvent::Stopped { generation: 1 })
        .unwrap();
    assert_eq!(seat.poll_lifecycle(), Door::Closed);
    assert!(
        matches!(
            seat.state(),
            AccessState::Enabling | AccessState::Enabled(_)
        ),
        "the stop starts access again"
    );
    assert!(seat.reopen.is_none());
    assert_eq!(seat.shutdown_for_exit(), Door::Closed);
}

#[test]
fn a_restart_that_fails_leaves_access_off() {
    let directory = crate::scratch::ScratchDir::new("seat-reopen-fails");
    let blocked = directory.join("instances");
    std::fs::write(&blocked, b"a file where the descriptor directory goes").unwrap();
    let (mut seat, _gateway) = enabled();
    seat.last_opener = Some(opener(blocked));
    assert_eq!(seat.request_permission(chart(), false, true), Door::Closed);
    seat.lifecycle_tx
        .send(LifecycleEvent::Stopped { generation: 1 })
        .unwrap();
    let deadline = Instant::now() + Duration::from_millis(EXIT_SHUTDOWN_TIMEOUT_MS);
    let _ = seat.poll_lifecycle();
    while !seat.is_disabled() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
        let _ = seat.poll_lifecycle();
    }
    assert!(seat.is_disabled(), "a failed restart is off, never open");
    assert_eq!(seat.grant_generation(), 3, "a restart was attempted");
    assert!(seat.scopes().is_empty(), "and shows the narrowed grant");
}

#[test]
fn turning_access_off_cancels_a_pending_restart() {
    let (mut seat, _gateway) = enabled();
    let directory = crate::scratch::ScratchDir::new("seat-reopen-cancel");
    seat.last_opener = Some(opener(directory.join("instances")));
    assert_eq!(seat.request_permission(chart(), false, true), Door::Closed);
    assert_eq!(seat.request_disable(), Door::Closed);
    seat.lifecycle_tx
        .send(LifecycleEvent::Stopped { generation: 1 })
        .unwrap();
    assert_eq!(seat.poll_lifecycle(), Door::Closed);
    assert!(seat.is_disabled(), "off stays off");
}
