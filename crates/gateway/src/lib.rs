//! The loopback control gateway: the listener, its threads and its clock.
//!
//! `CLAUDE.md` keeps sockets, threads and the wall clock out of every crate
//! below `app`; this crate is the one place the local control plane binds
//! them, for `app` alone, the way `feed` is for the venues. It listens on
//! literal IPv4 loopback only, authenticates each connection against the
//! private descriptor it publishes, rate-limits it, answers worker-side reads
//! itself, and hands every other request to the application thread as a
//! typed [`UiRequest`] whose answer comes back on that request's own channel.
//!
//! Nothing else crosses: the application thread sees requests, connection
//! statuses and lifecycle events, never a socket; this crate sees the
//! [`ServedContract`] the application built, never a window. Owner: the
//! control plane. [`AccessSeat`] owns the access lifecycle and the one
//! authority check a [`UiRequest`] passes when it runs; the UI-thread host
//! that holds the seat and drains requests is `app`'s
//! `control::gateway::ControlAccess`.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable
    )
)]

mod invariant;

use std::collections::BTreeSet;
use std::io;
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender};
use quantick_control::error::ControlError;
use quantick_control::id::{
    CapabilityId, ConnectionId, InstanceId, PermissionId, PrincipalId, ProcessNonce, ProfileId,
};
use quantick_control::limits::CONTROL_RUNTIME_ID_BYTES;
use quantick_control::registry::ControlRegistry;
use quantick_control::wire::{ActorContext, ActorKind, RequestEnvelope, WireU64};
use quantick_control_handlers::local_invoke::UiActor;
use quantick_control_handlers::observer::{
    ObserverContract, PreparedRequest, UiReadExecution, WorkerReadPort,
};
use quantick_control_handlers::wire::evidence::SessionIdentity;
use quantick_control_host::dispatch::DispatchState;
use quantick_control_host::gateway_limits::GatewayLimits;
use quantick_control_host::journal::JournalSignal;
use quantick_control_host::system::BuildIdentity;
use serde_json::Value;

mod error;
mod seat;
mod server;

pub use error::GatewayError;
pub use seat::{AccessSeat, AccessState, Door};
use server::random_bytes;
#[cfg(feature = "test-support")]
pub use server::{AnswerBeforeWrite, AnswerWritten};
pub use server::{drain_bounded_since, elapsed_us_since, runtime_id_bytes};

const GATEWAY_COMMAND_CAPACITY: usize = 64;
const GATEWAY_STATUS_CAPACITY: usize = 256;
const GATEWAY_CRITICAL_STATUS_SLOTS_PER_CONNECTION: usize = 2;
/// How often the accept loop polls its non-blocking listener and commands.
pub const ACCEPT_POLL_MS: u64 = 5;
/// How often the waiter manager re-checks deadlines and the cancellation
/// flag when no tick arrives; a parked wait never waits longer than this past
/// its own timeout.
const WAITER_POLL_MS: u64 = 250;

/// Milliseconds since the Unix epoch: the one wall-clock read this crate
/// makes, for the timestamps the descriptor, the statuses, the idempotency
/// store and the actor context carry. A clock before the epoch reads as 0.
fn wall_clock_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// What the gateway asks of the contract it serves: the registry a handshake
/// is checked against, request preparation, the worker-side reads, and the
/// output check every success passes. The application's
/// [`ObserverContract`] is the implementation.
pub trait ServedContract: WorkerReadPort + Send + Sync {
    fn registry(&self) -> &ControlRegistry;
    fn prepare(
        &self,
        envelope: RequestEnvelope,
        effective_scopes: &BTreeSet<PermissionId>,
    ) -> Result<PreparedRequest, ControlError>;
    fn validate_output(
        &self,
        capability_id: &CapabilityId,
        capability_version: u32,
        result: &Value,
    ) -> bool;
}

impl<H: ?Sized + 'static, A> ServedContract for ObserverContract<H, A>
where
    Self: Send + Sync,
{
    fn registry(&self) -> &ControlRegistry {
        ObserverContract::registry(self)
    }
    fn prepare(
        &self,
        envelope: RequestEnvelope,
        effective_scopes: &BTreeSet<PermissionId>,
    ) -> Result<PreparedRequest, ControlError> {
        ObserverContract::prepare(self, envelope, effective_scopes)
    }
    fn validate_output(
        &self,
        capability_id: &CapabilityId,
        capability_version: u32,
        result: &Value,
    ) -> bool {
        ObserverContract::validate_output(self, capability_id, capability_version, result)
    }
}

#[derive(Clone)]
pub struct ProcessIdentity {
    pub instance_id: InstanceId,
    pub process_nonce: ProcessNonce,
    pub process_started_at_unix_ms: i64,
    pub ui_actor: UiActor,
}

impl ProcessIdentity {
    pub fn generate() -> Result<Self, GatewayError> {
        let ui_actor = UiActor {
            principal_id: PrincipalId::from_bytes(random_bytes::<CONTROL_RUNTIME_ID_BYTES>()?),
            connection_id: ConnectionId::from_bytes(random_bytes::<CONTROL_RUNTIME_ID_BYTES>()?),
        };
        Ok(Self {
            ui_actor,
            instance_id: InstanceId::from_bytes(random_bytes::<CONTROL_RUNTIME_ID_BYTES>()?),
            process_nonce: ProcessNonce::from_bytes(random_bytes::<CONTROL_RUNTIME_ID_BYTES>()?),
            process_started_at_unix_ms: wall_clock_ms(),
        })
    }

    /// What names this run of the process, for the reads that record it. The
    /// instance identifier travels on every envelope already; this is the
    /// other half — which *session* of that instance answered.
    pub fn session(&self) -> SessionIdentity {
        SessionIdentity {
            session_id: self.process_nonce.clone(),
            process_started_at_unix_ms: self.process_started_at_unix_ms,
        }
    }
}

#[derive(Clone, Default)]
pub struct GatewayOptions {
    pub limits: GatewayLimits,
    #[cfg(feature = "test-support")]
    pub descriptor_directory: Option<PathBuf>,
    /// Test build only: see [`AnswerWritten`].
    #[cfg(feature = "test-support")]
    pub answer_written: Option<AnswerWritten>,
    #[cfg(feature = "test-support")]
    pub answer_before_write: Option<AnswerBeforeWrite>,
}

#[derive(Clone)]
pub struct GatewayStart {
    pub identity: ProcessIdentity,
    /// The application's version and commit, which the descriptor and every
    /// handshake report.
    pub build: BuildIdentity,
    /// The highest profile any connection of this run may hold — what the
    /// human granted in the panel, never what a client asks for.
    pub profile_ceiling: ProfileId,
    pub granted_scopes: BTreeSet<PermissionId>,
    pub grant_generation: u64,
    pub options: GatewayOptions,
    pub cancellation: Arc<AtomicBool>,
    pub journal_signal: Arc<JournalSignal>,
    pub journal_ticks: Receiver<()>,
}

/// Start one gateway run on its own thread. It reports through `lifecycle`
/// and calls `wake` whenever the application thread has something to read.
pub fn spawn(
    start: GatewayStart,
    contract: Arc<dyn ServedContract>,
    lifecycle: Sender<LifecycleEvent>,
    wake: impl Fn() + Send + Sync + 'static,
) -> io::Result<()> {
    thread::Builder::new()
        .name("quantick-control-gateway".to_owned())
        .spawn(move || server::gateway_main(start, contract, lifecycle, wake))
        .map(drop)
}

pub struct GatewayRuntime {
    pub grant_generation: u64,
    pub requests: Receiver<UiRequest>,
    pub statuses: Receiver<ConnectionStatus>,
    pub commands: Sender<GatewayCommand>,
    pub cancellation: Arc<AtomicBool>,
    pub public: GatewayPublicInfo,
}

impl GatewayRuntime {
    pub fn request_shutdown(&self) {
        self.cancellation.store(true, Ordering::Release);
        let _ = self.commands.try_send(GatewayCommand::Shutdown);
    }

    pub fn revoke(&self, connection_id: ConnectionId) {
        let _ = self
            .commands
            .try_send(GatewayCommand::Revoke(connection_id));
    }
}

#[derive(Clone, Debug)]
pub struct GatewayPublicInfo {
    pub instance_id: InstanceId,
    pub port: u16,
    pub descriptor_path: PathBuf,
    pub published_at_unix_ms: i64,
}

pub enum LifecycleEvent {
    Started {
        generation: u64,
        runtime: GatewayRuntime,
    },
    Failed {
        generation: u64,
        message: String,
    },
    Stopped {
        generation: u64,
    },
}

#[derive(Clone, Debug)]
pub struct ConnectedClient {
    pub connection_id: ConnectionId,
    pub client_name: String,
    pub connected_at_unix_ms: i64,
    pub requested_profile: ProfileId,
    pub effective_profile: ProfileId,
    pub effective_scopes: BTreeSet<PermissionId>,
    pub last_request_at_unix_ms: Option<i64>,
}

pub enum ConnectionStatus {
    Connected(ConnectedClient),
    Requested {
        connection_id: ConnectionId,
        at_unix_ms: i64,
    },
    Disconnected(ConnectionId),
}

/// What the application asks of a running gateway.
pub enum GatewayCommand {
    Shutdown,
    Revoke(ConnectionId),
}

/// What a connection thread tells the accept loop about its own socket, on a
/// channel of its own so the application never sees or sends one.
enum SocketEvent {
    Identified {
        socket_key: u64,
        connection_id: ConnectionId,
    },
    Finished {
        socket_key: u64,
    },
}

struct TrackedSocket {
    stream: TcpStream,
    connection_id: Option<ConnectionId>,
}

/// Who a connection is, as the handshake proved it. Every action that
/// connection asks for is signed with this: the payload never names an actor.
#[derive(Clone, Debug)]
struct RemoteActor {
    principal_id: PrincipalId,
    client_name: String,
    connection_id: ConnectionId,
}

impl RemoteActor {
    /// The actor for one request of this connection.
    fn context(&self, request: &RequestEnvelope) -> ActorContext {
        ActorContext {
            actor_kind: ActorKind::Agent,
            principal_id: self.principal_id.clone(),
            client_name: self.client_name.clone(),
            connection_id: self.connection_id.clone(),
            request_id: request.request_id.clone(),
            reason: request.reason.clone(),
            requested_at_unix_ms: wall_clock_ms(),
        }
    }
}

pub struct UiRequest {
    pub window_id: Option<WireU64>,
    pub prepared: PreparedRequest,
    /// Present when the request is an action: the connection's proved actor.
    pub actor: Option<Box<ActorContext>>,
    pub connection_id: ConnectionId,
    pub grant_generation: u64,
    pub deadline: Instant,
    /// Set once this request is past every pre-dispatch refusal, so the
    /// response worker can tell "never ran" from "may have run" when it stops
    /// hearing back. The idempotency store is what needs the difference.
    pub started: Arc<DispatchState>,
    pub response: Sender<Result<UiReadExecution, ControlError>>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DrainObservation {
    pub processed: usize,
    pub elapsed_us: u64,
    /// The drain stopped because the frame budget was spent — before any
    /// request ran (`processed == 0`: statuses and lifecycle ate it) or by
    /// the last capture. Not set when it stopped on the count ceiling or on
    /// an empty queue.
    pub budget_exceeded: bool,
    pub queue_has_more: bool,
}

#[cfg(test)]
mod tests;
