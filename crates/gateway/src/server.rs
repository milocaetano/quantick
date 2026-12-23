//! The gateway thread: the socket, the accept loop, and the dispatchers.
//!
//! Everything in this file runs away from the UI thread. It owns the listener,
//! authenticates each connection, rate-limits it, turns a request into either a
//! worker-thread answer or a bounded hand-off to the UI, parks the waits that
//! cannot be answered yet, and encodes every response. It never draws, and the
//! host never touches a socket: that thread boundary is the seam this
//! file was cut along, and an auditor asking what a client can put on the wire
//! reads this file whole.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, TryRecvError, TrySendError, bounded};

use quantick_control::codec::{BoundedCodec, CodecError, FrameRole};
use quantick_control::cursor::{EventCursor, resolve_event_read};
use quantick_control::descriptor::{
    INSTANCE_DESCRIPTOR_HOST, INSTANCE_DESCRIPTOR_TRANSPORT, INSTANCE_DESCRIPTOR_VERSION,
    InstanceDescriptor,
};
use quantick_control::envelope::{RequestEnvelope, ResponseEnvelope, ResponseOutcome};
use quantick_control::error::{ControlError, codes};
use quantick_control::handshake::{
    BearerToken, CURRENT_PROTOCOL_VERSION, HandshakeGrant, HandshakeReply, HandshakeResponse,
    ProtocolLimits, ProtocolVersionRange, accept_handshake,
};
use quantick_control::id::{ConnectionId, PermissionId, PrincipalId, ProfileId};
use quantick_control::limits::{
    CONTROL_MAX_BUFFERED_RESPONSE_SLOTS, CONTROL_MAX_PARKED_WAITERS,
    CONTROL_MAX_PARKED_WAITERS_PER_CONNECTION, CONTROL_REQUEST_TIMEOUT_MS,
    CONTROL_RUNTIME_ID_BYTES, CONTROL_TOKEN_BYTES, CONTROL_UI_BUDGET_US,
    CONTROL_UI_MAX_REQUESTS_PER_FRAME,
};
use quantick_control::wire::{ModuleRevision, WireU64};
use quantick_control_handlers::observer::{
    EventsReadInvocation, ParkedWait, PreparedDispatch, PreparedRequest, UiReadExecution,
};
use quantick_control_host::dispatch::{DispatchState, failure_response, try_reserve_in_flight};
use quantick_control_host::events::EventsReadInput;
use quantick_control_host::idempotency::{self, IdempotencyStore, IdempotencyTicket};
use quantick_control_host::journal::JournalSignal;
use quantick_control_host::rate::TokenBucket;
use quantick_control_local::discovery::publish_descriptor;
#[cfg(feature = "test-support")]
use quantick_control_local::discovery::publish_descriptor_in;
use quantick_control_wire::held::Invariant as _;

// Everything the gateway thread shares with the UI-thread host, named rather
// than globbed: the options it was started with, the channels and counters it
// reports through, and the request it hands across. None of them is a
// window, a painter or a piece of application state.
use super::{
    ACCEPT_POLL_MS, ConnectedClient, ConnectionStatus, DrainObservation, GATEWAY_COMMAND_CAPACITY,
    GATEWAY_CRITICAL_STATUS_SLOTS_PER_CONNECTION, GATEWAY_STATUS_CAPACITY, GatewayCommand,
    GatewayError, GatewayOptions, GatewayPublicInfo, GatewayRuntime, GatewayStart, LifecycleEvent,
    ProcessIdentity, RemoteActor, ServedContract, SocketEvent, TrackedSocket, UiRequest,
    WAITER_POLL_MS, wall_clock_ms,
};

mod answer;
#[cfg(feature = "test-support")]
pub use answer::{AnswerBeforeWrite, AnswerWritten};
use answer::{InFlightId, answer_and_release};

/// Microseconds spent since `started`, saturating.
///
/// One reading for everything that shares the frame budget, so the drain and
/// the captures that run before it are measuring the same thing.
pub fn elapsed_us_since(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX)
}

pub fn drain_bounded_since<T>(
    receiver: &Receiver<T>,
    started: Instant,
    already_processed: usize,
    mut handle: impl FnMut(T),
) -> DrainObservation {
    // Requests this frame already ran elsewhere (the screenshot waiters) count
    // against the same ceiling: one frame, one budget.
    let mut processed = already_processed;
    // Why the drain stopped is recorded where it stops, not re-derived from
    // a later clock reading: the count ceiling, the budget, or an empty queue
    // are three different diagnoses.
    let mut stopped_on_budget = false;
    loop {
        if processed >= CONTROL_UI_MAX_REQUESTS_PER_FRAME {
            break;
        }
        if elapsed_us_since(started) >= CONTROL_UI_BUDGET_US {
            stopped_on_budget = true;
            break;
        }
        match receiver.try_recv() {
            Ok(request) => {
                handle(request);
                processed += 1;
            }
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
        }
    }
    let elapsed_us = elapsed_us_since(started);
    DrainObservation {
        processed,
        elapsed_us,
        budget_exceeded: stopped_on_budget,
        queue_has_more: !receiver.is_empty(),
    }
}

pub(crate) fn gateway_main(
    start: GatewayStart,
    contract: Arc<dyn ServedContract>,
    lifecycle: Sender<LifecycleEvent>,
    wake: impl Fn() + Send + Sync + 'static,
) {
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
    if let Err(error) = gateway_run(start.clone(), contract, &lifecycle, wake) {
        let _ = lifecycle.send(LifecycleEvent::Failed {
            generation: start.grant_generation,
            message: error.to_string(),
        });
    }
}

fn gateway_run(
    start: GatewayStart,
    contract: Arc<dyn ServedContract>,
    lifecycle: &Sender<LifecycleEvent>,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Result<(), GatewayError> {
    start
        .options
        .limits
        .validate()
        .map_err(GatewayError::invalid)?;
    let token = BearerToken::from_bytes(random_bytes::<CONTROL_TOKEN_BYTES>()?);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| {
        GatewayError::unavailable(format!(
            "Could not bind the private loopback gateway: {error}"
        ))
    })?;
    listener.set_nonblocking(true).map_err(|error| {
        GatewayError::unavailable(format!("Could not configure the loopback gateway: {error}"))
    })?;
    let address = listener.local_addr().map_err(|error| {
        GatewayError::unavailable(format!(
            "Could not read the loopback gateway address: {error}"
        ))
    })?;
    if address.ip() != Ipv4Addr::LOCALHOST || address.port() == 0 {
        return Err(GatewayError::unavailable(
            "Gateway did not bind literal IPv4 loopback; access remains off.",
        ));
    }
    let published_at_unix_ms = wall_clock_ms();
    let descriptor = InstanceDescriptor {
        descriptor_version: INSTANCE_DESCRIPTOR_VERSION,
        instance_id: start.identity.instance_id.clone(),
        process_nonce: start.identity.process_nonce.clone(),
        process_id: std::process::id(),
        process_started_at_unix_ms: start.identity.process_started_at_unix_ms,
        application_version: start.build.application_version.to_owned(),
        application_commit: start.build.git_commit.unwrap_or("unknown").to_owned(),
        protocol_versions: ProtocolVersionRange::new(
            CURRENT_PROTOCOL_VERSION,
            CURRENT_PROTOCOL_VERSION,
        )
        .invariant("current protocol range is valid"),
        transport: INSTANCE_DESCRIPTOR_TRANSPORT.to_owned(),
        host: INSTANCE_DESCRIPTOR_HOST.to_owned(),
        port: address.port(),
        bearer_token: token.clone(),
        published_at_unix_ms,
    };
    #[cfg(feature = "test-support")]
    let published = match &start.options.descriptor_directory {
        Some(directory) => publish_descriptor_in(directory, &descriptor),
        None => publish_descriptor(&descriptor),
    };
    #[cfg(not(feature = "test-support"))]
    let published = publish_descriptor(&descriptor);
    let published = published.map_err(|error| {
        GatewayError::unavailable(format!(
            "Could not publish private gateway discovery; access remains off: {error}"
        ))
    })?;

    let (request_tx, request_rx) = bounded(start.options.limits.request_queue_capacity);
    let (status_tx, status_rx) = bounded(GATEWAY_STATUS_CAPACITY);
    let (command_tx, command_rx) = bounded(GATEWAY_COMMAND_CAPACITY);
    let (socket_tx, socket_rx) = bounded(GATEWAY_COMMAND_CAPACITY);
    let runtime = GatewayRuntime {
        grant_generation: start.grant_generation,
        requests: request_rx,
        statuses: status_rx,
        commands: command_tx.clone(),
        cancellation: Arc::clone(&start.cancellation),
        public: GatewayPublicInfo {
            instance_id: start.identity.instance_id.clone(),
            port: address.port(),
            descriptor_path: published.path().to_path_buf(),
            published_at_unix_ms,
        },
    };
    if lifecycle
        .send(LifecycleEvent::Started {
            generation: start.grant_generation,
            runtime,
        })
        .is_err()
    {
        let _ = published.remove();
        return Ok(());
    }
    wake();
    tracing::info!(
        target: "quantick::control",
        event_code = "CONTROL_GATEWAY_ENABLED",
        instance_id = %start.identity.instance_id,
        port = address.port(),
        "local observer gateway enabled"
    );

    let (park_tx, park_rx) = bounded(CONTROL_MAX_PARKED_WAITERS);
    {
        let ticks = start.journal_ticks.clone();
        let signal = Arc::clone(&start.journal_signal);
        let cancellation = Arc::clone(&start.cancellation);
        if thread::Builder::new()
            .name("quantick-control-waiters".to_owned())
            .spawn(move || waiter_manager(ticks, park_rx, signal, cancellation))
            .is_err()
        {
            // The descriptor is already on disk with this run's bearer token
            // and port. Leaving it there would advertise a token for a port
            // the operating system is about to hand to somebody else.
            let _ = published.remove();
            return Err(GatewayError::unavailable(
                "Could not start the gateway's waiter manager; access remains off.",
            ));
        }
    }
    let authority = Arc::new(ConnectionAuthority {
        identity: start.identity.clone(),
        build: start.build,
        bearer_token: token,
        profile_ceiling: start.profile_ceiling.clone(),
        granted_scopes: start.granted_scopes.clone(),
        grant_generation: start.grant_generation,
        options: start.options.clone(),
        contract,
        requests: request_tx,
        statuses: status_tx,
        sockets: socket_tx,
        global_in_flight: Arc::new(AtomicUsize::new(0)),
        cancellation: Arc::clone(&start.cancellation),
        wake: Arc::clone(&wake),
        journal_signal: Arc::clone(&start.journal_signal),
        park: park_tx,
        parked_waiters: Arc::new(AtomicUsize::new(0)),
        idempotency: Arc::new(IdempotencyStore::default()),
    });
    // Held for the run so that dropping the runtime alone never reads as a
    // shutdown; cancellation and `Shutdown` do.
    let _command_sender = command_tx;
    accept_loop(listener, command_rx, socket_rx, Arc::clone(&authority));

    if let Err(error) = published.remove() {
        tracing::warn!(
            target: "quantick::control",
            event_code = "CONTROL_DESCRIPTOR_REMOVE_FAILED",
            error = %error,
            "could not remove the local gateway descriptor"
        );
    }
    tracing::info!(
        target: "quantick::control",
        event_code = "CONTROL_GATEWAY_DISABLED",
        instance_id = %start.identity.instance_id,
        "local observer gateway disabled"
    );
    let _ = lifecycle.send(LifecycleEvent::Stopped {
        generation: start.grant_generation,
    });
    wake();
    Ok(())
}

/// A `wait_for_change` registered with the waiter manager: wake it when the
/// journal passes `target_sequence`, or at `deadline`.
struct ParkedWaiter {
    target_sequence: u64,
    deadline: Instant,
    wake: Sender<WakeReason>,
    /// The connection that parked it: a closed one releases the wait at the
    /// manager's next pass instead of holding its slots to the deadline.
    connection: Arc<ConnectionSlots>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WakeReason {
    Woken,
    TimedOut,
    Shutdown,
    Disconnected,
}

/// What one connection's reader and its response threads share: the
/// in-flight count and request IDs (contract §5.2), the parked waits it
/// holds, and whether its socket is still open.
struct ConnectionSlots {
    in_flight: AtomicUsize,
    in_flight_ids: Mutex<BTreeSet<quantick_control::id::RequestId>>,
    parked: AtomicUsize,
    closed: AtomicBool,
    #[cfg(feature = "test-support")]
    answer_written: Option<AnswerWritten>,
    #[cfg(feature = "test-support")]
    answer_before_write: Option<AnswerBeforeWrite>,
}

impl ConnectionSlots {
    fn new(
        #[cfg_attr(not(feature = "test-support"), allow(unused_variables))]
        options: &GatewayOptions,
    ) -> Arc<Self> {
        Arc::new(Self {
            in_flight: AtomicUsize::new(0),
            in_flight_ids: Mutex::new(BTreeSet::new()),
            parked: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
            #[cfg(feature = "test-support")]
            answer_written: options.answer_written.clone(),
            #[cfg(feature = "test-support")]
            answer_before_write: options.answer_before_write.clone(),
        })
    }

    /// A poisoned lock reads as "in flight": refusing a request is the safe
    /// side of a broken invariant.
    fn is_in_flight(&self, request_id: &quantick_control::id::RequestId) -> bool {
        self.in_flight_ids
            .lock()
            .map(|ids| ids.contains(request_id))
            .unwrap_or(true)
    }

    fn track(&self, request_id: &quantick_control::id::RequestId) {
        if let Ok(mut ids) = self.in_flight_ids.lock() {
            ids.insert(request_id.clone());
        }
    }

    fn forget(&self, request_id: &quantick_control::id::RequestId) {
        if let Ok(mut ids) = self.in_flight_ids.lock() {
            ids.remove(request_id);
        }
    }
}

/// The waiter manager: one thread per gateway run that owns the parked
/// waiters, listens to the journal's tick, and wakes each waiter when its
/// position is behind the journal or its deadline passed. The application
/// thread never sees it: it only stores an atomic and tries one send.
fn waiter_manager(
    ticks: Receiver<()>,
    park: Receiver<ParkedWaiter>,
    signal: Arc<JournalSignal>,
    cancellation: Arc<AtomicBool>,
) {
    let mut waiters: Vec<ParkedWaiter> = Vec::new();
    loop {
        let now = Instant::now();
        let poll = waiters
            .iter()
            .map(|waiter| waiter.deadline.saturating_duration_since(now))
            .min()
            .unwrap_or(Duration::from_millis(WAITER_POLL_MS))
            .min(Duration::from_millis(WAITER_POLL_MS));
        crossbeam_channel::select! {
            // A disconnected receiver is *always* ready: without this the
            // journal going away would spin this thread at full speed
            // instead of ending it.
            recv(ticks) -> tick => if tick.is_err() { break },
            recv(park) -> waiter => match waiter {
                Ok(waiter) => waiters.push(waiter),
                Err(_) => break,
            },
            default(poll) => {}
        }
        if cancellation.load(Ordering::Acquire) {
            for waiter in waiters.drain(..) {
                let _ = waiter.wake.send(WakeReason::Shutdown);
            }
            break;
        }
        let next = signal.next_sequence();
        let now = Instant::now();
        waiters.retain(|waiter| {
            if waiter.connection.closed.load(Ordering::Acquire) {
                let _ = waiter.wake.send(WakeReason::Disconnected);
                false
            } else if next > waiter.target_sequence {
                let _ = waiter.wake.send(WakeReason::Woken);
                false
            } else if now >= waiter.deadline {
                let _ = waiter.wake.send(WakeReason::TimedOut);
                false
            } else {
                true
            }
        });
    }
    for waiter in waiters.drain(..) {
        let _ = waiter.wake.send(WakeReason::Shutdown);
    }
}

struct ConnectionAuthority {
    identity: ProcessIdentity,
    build: quantick_control::system::BuildIdentity,
    bearer_token: BearerToken,
    profile_ceiling: ProfileId,
    granted_scopes: BTreeSet<PermissionId>,
    grant_generation: u64,
    options: GatewayOptions,
    contract: Arc<dyn ServedContract>,
    requests: Sender<UiRequest>,
    statuses: Sender<ConnectionStatus>,
    sockets: Sender<SocketEvent>,
    global_in_flight: Arc<AtomicUsize>,
    cancellation: Arc<AtomicBool>,
    wake: Arc<dyn Fn() + Send + Sync>,
    journal_signal: Arc<JournalSignal>,
    park: Sender<ParkedWaiter>,
    parked_waiters: Arc<AtomicUsize>,
    /// Replayable outcomes for the keys the descriptors declare
    /// `IdempotencyPolicy::Optional`. Shared across this grant's
    /// connections and scoped per principal inside.
    idempotency: Arc<IdempotencyStore>,
}

fn accept_loop(
    listener: TcpListener,
    commands: Receiver<GatewayCommand>,
    socket_events: Receiver<SocketEvent>,
    authority: Arc<ConnectionAuthority>,
) {
    let mut sockets = BTreeMap::<u64, TrackedSocket>::new();
    let mut next_socket_key = 1u64;
    let mut shutdown = false;
    // Capacity rejections answer off this thread; this counts the ones still
    // in flight so a reconnect loop cannot spawn threads without bound.
    let rejecting = Arc::new(AtomicUsize::new(0));
    while !shutdown && !authority.cancellation.load(Ordering::Acquire) {
        loop {
            track_sockets(&socket_events, &mut sockets);
            match commands.try_recv() {
                Ok(GatewayCommand::Shutdown) => {
                    shutdown = true;
                    break;
                }
                Ok(GatewayCommand::Revoke(connection_id)) => {
                    // Drained after the revoke arrived: a connection is
                    // identified before its `Connected` status is sent, and
                    // the application revokes only what it saw connect, so
                    // this drain always finds the revoked socket tracked.
                    track_sockets(&socket_events, &mut sockets);
                    for socket in sockets.values() {
                        if socket.connection_id.as_ref() == Some(&connection_id) {
                            let _ = socket.stream.shutdown(Shutdown::Both);
                        }
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    shutdown = true;
                    break;
                }
            }
        }
        if shutdown {
            break;
        }
        if authority.cancellation.load(Ordering::Acquire) {
            break;
        }
        loop {
            match listener.accept() {
                Ok((stream, peer)) => {
                    if peer.ip() != Ipv4Addr::LOCALHOST {
                        let _ = stream.shutdown(Shutdown::Both);
                        continue;
                    }
                    if stream.set_nonblocking(false).is_err() {
                        let _ = stream.shutdown(Shutdown::Both);
                        continue;
                    }
                    if sockets.len() >= authority.options.limits.max_connections {
                        // Off the accept thread: the rejection reads the
                        // client's handshake first (see the function), which
                        // may wait up to the handshake timeout. Bounded, for
                        // the same reason the connections are: a peer that
                        // reconnects in a loop would otherwise spawn a thread
                        // per attempt, each living to the handshake timeout.
                        if !try_reserve_in_flight(
                            &rejecting,
                            authority.options.limits.max_connections,
                        ) {
                            let _ = stream.shutdown(Shutdown::Both);
                            continue;
                        }
                        let options = authority.options.clone();
                        let in_flight = Arc::clone(&rejecting);
                        let spawned = thread::Builder::new()
                            .name("quantick-control-reject".to_owned())
                            .spawn(move || {
                                reject_connection_capacity(stream, &options);
                                in_flight.fetch_sub(1, Ordering::AcqRel);
                            });
                        if spawned.is_err() {
                            rejecting.fetch_sub(1, Ordering::AcqRel);
                        }
                        continue;
                    }
                    let Some(next_socket_key_value) = next_socket_key.checked_add(1) else {
                        let _ = stream.shutdown(Shutdown::Both);
                        tracing::error!(
                            target: "quantick::control",
                            event_code = "CONTROL_SOCKET_ID_EXHAUSTED",
                            "local gateway exhausted its monotonic socket identity space"
                        );
                        shutdown = true;
                        break;
                    };
                    let socket_key = next_socket_key;
                    next_socket_key = next_socket_key_value;
                    let tracked = match stream.try_clone() {
                        Ok(stream) => stream,
                        Err(_) => {
                            let _ = stream.shutdown(Shutdown::Both);
                            continue;
                        }
                    };
                    sockets.insert(
                        socket_key,
                        TrackedSocket {
                            stream: tracked,
                            connection_id: None,
                        },
                    );
                    let connection_authority = Arc::clone(&authority);
                    let spawn = thread::Builder::new()
                        .name(format!("quantick-control-connection-{socket_key}"))
                        .spawn(move || connection_main(socket_key, stream, connection_authority));
                    if spawn.is_err()
                        && let Some(socket) = sockets.remove(&socket_key)
                    {
                        let _ = socket.stream.shutdown(Shutdown::Both);
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                // A peer that reset or aborted before accept, or a signal, is
                // that connection's failure, not the listener's: the gateway
                // stays up for everyone else.
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::ConnectionAborted
                            | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    tracing::debug!(
                        target: "quantick::control",
                        event_code = "CONTROL_GATEWAY_ACCEPT_TRANSIENT",
                        error = %error,
                        "loopback gateway accept hit a transient error; continuing"
                    );
                    continue;
                }
                Err(error) => {
                    tracing::warn!(
                        target: "quantick::control",
                        event_code = "CONTROL_GATEWAY_ACCEPT_FAILED",
                        error = %error,
                        "loopback gateway accept failed; access is stopping"
                    );
                    shutdown = true;
                    break;
                }
            }
        }
        if shutdown {
            break;
        }
        thread::sleep(Duration::from_millis(ACCEPT_POLL_MS));
    }
    for socket in sockets.values() {
        let _ = socket.stream.shutdown(Shutdown::Both);
    }
}

fn reject_connection_capacity(mut stream: TcpStream, options: &GatewayOptions) {
    let _ = stream.set_read_timeout(Some(options.limits.handshake_timeout));
    let _ = stream.set_write_timeout(Some(options.limits.handshake_timeout));
    let codec = BoundedCodec::handshake();
    // Read the client's handshake before answering: closing a socket with
    // unread data resets it, and a reset can discard the rejection before
    // the client has read it. A frame that never comes or is malformed
    // changes nothing — the answer is the same.
    let _ = codec.read_handshake_request(&mut stream);
    let reply = HandshakeReply::Rejected {
        error: ControlError::known(
            codes::BACKPRESSURE,
            "local gateway connection capacity is full",
            true,
        ),
    };
    if let Ok(frame) = codec.encode(FrameRole::Response, &reply) {
        let _ = stream.write_all(&frame);
    }
    let _ = stream.shutdown(Shutdown::Both);
}

/// Apply every socket event already queued to the tracked sockets.
fn track_sockets(events: &Receiver<SocketEvent>, sockets: &mut BTreeMap<u64, TrackedSocket>) {
    while let Ok(event) = events.try_recv() {
        match event {
            SocketEvent::Identified {
                socket_key,
                connection_id,
            } => {
                if let Some(socket) = sockets.get_mut(&socket_key) {
                    socket.connection_id = Some(connection_id);
                }
            }
            SocketEvent::Finished { socket_key } => {
                sockets.remove(&socket_key);
            }
        }
    }
}

fn connection_main(socket_key: u64, mut stream: TcpStream, authority: Arc<ConnectionAuthority>) {
    let result = connection_session(&mut stream, socket_key, &authority);
    if let Err(error_code) = result {
        tracing::debug!(
            target: "quantick::control",
            event_code = "CONTROL_CONNECTION_CLOSED",
            error_code,
            "local control connection closed"
        );
    }
    let _ = stream.shutdown(Shutdown::Both);
    let _ = authority
        .sockets
        .try_send(SocketEvent::Finished { socket_key });
}

fn connection_session(
    stream: &mut TcpStream,
    socket_key: u64,
    authority: &Arc<ConnectionAuthority>,
) -> Result<(), &'static str> {
    let (handshake, actor) = accept_client(stream, socket_key, authority)?;
    // One request timeout bounds how long a frame may take to arrive once it
    // has started; a timeout with nothing received is an idle client and is
    // not an error (see the read loop in `serve_requests`).
    stream
        .set_read_timeout(Some(authority.options.limits.request_timeout))
        .map_err(|_| codes::INSTANCE_GONE)?;
    stream
        .set_write_timeout(Some(authority.options.limits.request_timeout))
        .map_err(|_| codes::INSTANCE_GONE)?;

    let writer_stream = stream.try_clone().map_err(|_| codes::INSTANCE_GONE)?;
    let conn = Arc::new(Connection {
        writer: Arc::new(Mutex::new(writer_stream)),
        codec: BoundedCodec::default(),
        // Request IDs in flight on this connection (contract §5.2: a
        // duplicate is rejected while the first is still executing).
        // Requests that leave for the application thread and parked waits
        // are in flight from the reader's point of view; a worker-side read
        // is answered before the next frame is read.
        slots: ConnectionSlots::new(&authority.options),
        handshake,
        actor,
        authority: Arc::clone(authority),
    });
    let connection_id = &conn.actor.connection_id;
    (authority.wake)();
    tracing::info!(
        target: "quantick::control",
        event_code = "CONTROL_CLIENT_CONNECTED",
        connection_id = %connection_id,
        client_name = %conn.actor.client_name,
        effective_profile = %conn.handshake.effective_profile,
        "authenticated local control client connected"
    );
    serve_requests(stream, &conn);
    // The socket is gone: this connection's parked waits release their slots
    // at the manager's next pass instead of holding them to the deadline.
    conn.slots.closed.store(true, Ordering::Release);
    // This connection's principal dies with it, so nothing it recorded can
    // ever be replayed again. Freeing the entries keeps the store's cap for
    // the connections that are still running.
    authority
        .idempotency
        .forget_principal(&conn.actor.principal_id);

    if authority
        .statuses
        .try_send(ConnectionStatus::Disconnected(connection_id.clone()))
        .is_err()
    {
        tracing::warn!(
            target: "quantick::control",
            event_code = "CONTROL_CONNECTION_STATUS_DROPPED",
            connection_id = %connection_id,
            "reserved connection status capacity was unexpectedly exhausted"
        );
    }
    (authority.wake)();
    tracing::info!(
        target: "quantick::control",
        event_code = "CONTROL_CLIENT_DISCONNECTED",
        connection_id = %connection_id,
        "local control client disconnected"
    );
    Ok(())
}

/// One authenticated connection: its answer path, its slots, what its
/// handshake granted and who it is. The reader and every thread it hands a
/// request to share it.
struct Connection {
    writer: Arc<Mutex<TcpStream>>,
    codec: BoundedCodec,
    slots: Arc<ConnectionSlots>,
    handshake: HandshakeResponse,
    actor: RemoteActor,
    authority: Arc<ConnectionAuthority>,
}

impl Connection {
    /// Write the terminal answer to a request, releasing `in_flight` if held.
    fn answer(&self, response: ResponseEnvelope, in_flight: Option<InFlightId>) {
        answer_and_release(&self.writer, &self.codec, response, in_flight);
    }

    /// Answer `request` with a known error, releasing `in_flight` with it.
    fn refuse(
        &self,
        request: &RequestEnvelope,
        code: &str,
        message: &str,
        retryable: bool,
        in_flight: Option<InFlightId>,
    ) {
        let error = ControlError::known(code, message, retryable);
        self.answer(failure_response(request, error), in_flight);
    }

    /// Answer `request` with retryable backpressure, releasing `in_flight`.
    fn busy(&self, request: &RequestEnvelope, message: &str, in_flight: Option<InFlightId>) {
        self.refuse(request, codes::BACKPRESSURE, message, true, in_flight);
    }
}

/// Read, authenticate and admit a handshake; every refusal is answered first.
fn accept_client(
    stream: &mut TcpStream,
    socket_key: u64,
    authority: &Arc<ConnectionAuthority>,
) -> Result<(HandshakeResponse, RemoteActor), &'static str> {
    stream
        .set_read_timeout(Some(authority.options.limits.handshake_timeout))
        .map_err(|_| codes::AUTH_FAILED)?;
    stream
        .set_write_timeout(Some(authority.options.limits.handshake_timeout))
        .map_err(|_| codes::AUTH_FAILED)?;
    let handshake_codec = BoundedCodec::handshake();
    let handshake = match handshake_codec.read_handshake_request(stream) {
        Ok(request) => request,
        Err(_) => {
            send_handshake_rejection(
                stream,
                &handshake_codec,
                ControlError::known(codes::INVALID_REQUEST, "invalid handshake frame", false),
            );
            return Err(codes::INVALID_REQUEST);
        }
    };
    let connection_id = ConnectionId::from_bytes(
        random_bytes::<CONTROL_RUNTIME_ID_BYTES>().map_err(|_| codes::AUTH_FAILED)?,
    );
    let principal_id = PrincipalId::from_bytes(
        random_bytes::<CONTROL_RUNTIME_ID_BYTES>().map_err(|_| codes::AUTH_FAILED)?,
    );
    let remote_actor = RemoteActor {
        principal_id: principal_id.clone(),
        client_name: handshake.client_name.clone(),
        connection_id: connection_id.clone(),
    };
    let grant = handshake_grant(authority, connection_id.clone(), principal_id);
    let accepted = match accept_handshake(&handshake, &grant, authority.contract.registry()) {
        Ok(response) => response,
        Err(error) => {
            let code = match error.code.as_str() {
                codes::AUTH_FAILED => codes::AUTH_FAILED,
                codes::VERSION_UNSUPPORTED => codes::VERSION_UNSUPPORTED,
                codes::INVALID_REQUEST => codes::INVALID_REQUEST,
                _ => codes::PERMISSION_DENIED,
            };
            send_handshake_rejection(stream, &handshake_codec, error);
            tracing::warn!(
                target: "quantick::control",
                event_code = "CONTROL_AUTHENTICATION_FAILED",
                error_code = code,
                "local control authentication failed"
            );
            return Err(code);
        }
    };
    // Admission before acceptance: a client told "accepted" and then dropped
    // for a saturated channel would learn of it only on its first request,
    // as `control.instance_gone`. Refused here, it hears backpressure.
    let connected_at_unix_ms = wall_clock_ms();
    let client = ConnectedClient {
        connection_id: connection_id.clone(),
        client_name: handshake.client_name.clone(),
        connected_at_unix_ms,
        requested_profile: handshake.requested_profile.clone(),
        effective_profile: accepted.effective_profile.clone(),
        effective_scopes: accepted.effective_scopes.clone(),
        last_request_at_unix_ms: None,
    };
    let saturated = || {
        ControlError::known(
            codes::BACKPRESSURE,
            "local gateway is saturated; retry shortly",
            true,
        )
    };
    if authority
        .sockets
        .try_send(SocketEvent::Identified {
            socket_key,
            connection_id: connection_id.clone(),
        })
        .is_err()
    {
        send_handshake_rejection(stream, &handshake_codec, saturated());
        return Err(codes::BACKPRESSURE);
    }
    if authority.statuses.len()
        >= activity_status_high_watermark(authority.options.limits.max_connections)
        || authority
            .statuses
            .try_send(ConnectionStatus::Connected(client))
            .is_err()
    {
        send_handshake_rejection(stream, &handshake_codec, saturated());
        return Err(codes::BACKPRESSURE);
    }
    let frame = handshake_codec
        .encode(
            FrameRole::Response,
            &HandshakeReply::Accepted(accepted.clone()),
        )
        .map_err(|_| codes::AUTH_FAILED)?;
    if stream.write_all(&frame).is_err() {
        // The application already heard "connected": tell it the truth.
        let _ = authority
            .statuses
            .try_send(ConnectionStatus::Disconnected(connection_id.clone()));
        (authority.wake)();
        return Err(codes::INSTANCE_GONE);
    }
    Ok((accepted, remote_actor))
}

/// What this gateway offers a client that authenticates.
fn handshake_grant(
    authority: &ConnectionAuthority,
    connection_id: ConnectionId,
    principal_id: PrincipalId,
) -> HandshakeGrant {
    HandshakeGrant {
        protocol_versions: ProtocolVersionRange::new(
            CURRENT_PROTOCOL_VERSION,
            CURRENT_PROTOCOL_VERSION,
        )
        .invariant("current protocol range is valid"),
        instance_id: authority.identity.instance_id.clone(),
        process_nonce: authority.identity.process_nonce.clone(),
        bearer_token: authority.bearer_token.clone(),
        connection_id,
        principal_id,
        application_version: authority.build.application_version.to_owned(),
        application_commit: authority.build.git_commit.unwrap_or("unknown").to_owned(),
        profile_ceiling: authority.profile_ceiling.clone(),
        granted_scopes: authority.granted_scopes.clone(),
        // Advertise the timeout this gateway actually applies, so a client's
        // own patience is derived from the truth rather than the default.
        limits: ProtocolLimits {
            request_timeout_ms: u64::try_from(authority.options.limits.request_timeout.as_millis())
                .unwrap_or(CONTROL_REQUEST_TIMEOUT_MS),
            ..ProtocolLimits::default()
        },
    }
}

/// Check, prepare and dispatch each request until the socket ends.
fn serve_requests(stream: &mut TcpStream, conn: &Arc<Connection>) {
    let (authority, connection_id) = (&conn.authority, &conn.actor.connection_id);
    let mut rate_limiter = TokenBucket::client_requests(Instant::now());
    loop {
        let request = match conn.codec.read_request(stream) {
            Ok(request) => request,
            // Nothing arrived within one request timeout: an idle client, not
            // a stalled frame. The connection stays unless the gateway is
            // going away.
            Err(CodecError::IdleTimeout) => {
                if authority.cancellation.load(Ordering::Acquire) {
                    break;
                }
                continue;
            }
            // A frame that started and never finished inside the timeout, a
            // malformed frame, or a closed socket all end the connection: a
            // half-written frame must not hold a connection thread open.
            Err(_) => break,
        };
        if !rate_limiter.allow(Instant::now()) {
            let message = "client request rate limit is exhausted";
            conn.busy(&request, message, None);
            tracing::warn!(
                target: "quantick::control",
                event_code = "CONTROL_CLIENT_RATE_LIMITED",
                connection_id = %connection_id,
                "local control client exceeded its request rate"
            );
            continue;
        }
        if conn.slots.is_in_flight(&request.request_id) {
            let message = "request_id is already in flight on this connection";
            conn.refuse(&request, codes::INVALID_REQUEST, message, false, None);
            continue;
        }
        if authority.statuses.len()
            < activity_status_high_watermark(authority.options.limits.max_connections)
            && authority
                .statuses
                .try_send(ConnectionStatus::Requested {
                    connection_id: connection_id.clone(),
                    at_unix_ms: wall_clock_ms(),
                })
                .is_ok()
        {
            (authority.wake)();
        }
        if request.instance_id != authority.identity.instance_id {
            let message = "request names a different running instance";
            conn.refuse(&request, codes::INSTANCE_GONE, message, false, None);
            continue;
        }
        if request.protocol_version != conn.handshake.protocol_version {
            let message = "request protocol version differs from the negotiated version";
            conn.refuse(&request, codes::VERSION_UNSUPPORTED, message, false, None);
            continue;
        }
        let prepared = match authority
            .contract
            .prepare(request.clone(), &conn.handshake.effective_scopes)
        {
            Ok(prepared) => prepared,
            Err(error) => {
                conn.answer(failure_response(&request, error), None);
                continue;
            }
        };
        let ticket = match idempotency::admitted(
            &authority.idempotency,
            &authority.identity.instance_id,
            &conn.actor.principal_id,
            &prepared.envelope,
            wall_clock_ms(),
        ) {
            Ok(ticket) => ticket,
            Err(answered) => {
                conn.answer(*answered, None);
                continue;
            }
        };
        dispatch_prepared(prepared, ticket, None, conn);
    }
}

pub(crate) fn activity_status_high_watermark(max_connections: usize) -> usize {
    GATEWAY_STATUS_CAPACITY.saturating_sub(
        max_connections.saturating_mul(GATEWAY_CRITICAL_STATUS_SLOTS_PER_CONNECTION),
    )
}

fn dispatch_prepared(
    prepared: PreparedRequest,
    ticket: Option<IdempotencyTicket>,
    in_flight: Option<InFlightId>,
    conn: &Arc<Connection>,
) {
    let (authority, handshake) = (&conn.authority, &conn.handshake);
    if let PreparedDispatch::Parked(wait) = &prepared.dispatch {
        let wait = wait.clone();
        dispatch_parked_wait(prepared, wait, conn);
        return;
    }
    // A wait that parked under this ID hands its `in_flight` here: the ID
    // stays in flight until its read is answered or refused, and every
    // terminal path below releases it with its answer.
    if !try_reserve_in_flight(
        &authority.global_in_flight,
        CONTROL_MAX_BUFFERED_RESPONSE_SLOTS,
    ) {
        let message = "global buffered response capacity is full";
        conn.busy(&prepared.envelope, message, in_flight);
        return;
    }
    if let Some(result) = prepared.dispatch.execute_worker(
        &*authority.contract,
        &authority.identity.instance_id,
        &handshake.effective_profile,
        &handshake.effective_scopes,
        &handshake.effective_limits,
        wall_clock_ms(),
    ) {
        let response = serialize_worker_result(&*authority.contract, &prepared.envelope, result);
        if let Some(ticket) = ticket.as_ref() {
            authority
                .idempotency
                .record(ticket, &response, wall_clock_ms());
        }
        conn.answer(response, in_flight);
        authority.global_in_flight.fetch_sub(1, Ordering::AcqRel);
        return;
    }
    if !try_reserve_in_flight(
        &conn.slots.in_flight,
        authority.options.limits.max_in_flight_per_connection,
    ) {
        authority.global_in_flight.fetch_sub(1, Ordering::AcqRel);
        let message = "connection in-flight request capacity is full";
        conn.busy(&prepared.envelope, message, in_flight);
        return;
    }

    let envelope = prepared.envelope.clone();
    let in_flight =
        in_flight.unwrap_or_else(|| InFlightId::track(&conn.slots, &envelope.request_id));
    // Handed over through a slot the worker takes it from, so a worker that
    // cannot start leaves it here, to be released with the refusal.
    let handoff = Arc::new(Mutex::new(Some(in_flight)));
    let worker_in_flight = Arc::clone(&handoff);
    let (response_tx, response_rx) = bounded(1);
    let deadline = Instant::now() + authority.options.limits.request_timeout;
    let response_writer = Arc::clone(&conn.writer);
    let response_codec = conn.codec.clone();
    let response_slots = Arc::clone(&conn.slots);
    let response_global_in_flight = Arc::clone(&authority.global_in_flight);
    let contract = Arc::clone(&authority.contract);
    let response_ticket = ticket.clone();
    let response_idempotency = Arc::clone(&authority.idempotency);
    let settle_window = authority.options.limits.request_timeout;
    let started = Arc::new(DispatchState::default());
    let request_started = Arc::clone(&started);
    let wait_envelope = envelope.clone();
    let read_only = contract
        .registry()
        .capability(&envelope.capability_id, envelope.capability_version)
        .is_some_and(|descriptor| descriptor.read_only);
    let spawn = thread::Builder::new()
        .name(format!("quantick-control-response-{}", envelope.request_id))
        .spawn(move || {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let settled = response_rx.recv_timeout(remaining);
            let timed_out = matches!(settled, Err(crossbeam_channel::RecvTimeoutError::Timeout));
            let response = match settled {
                Ok(result) => serialize_ui_result(&*contract, &wait_envelope, result),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => failure_response(
                    &wait_envelope,
                    started.interrupted(codes::TIMEOUT, read_only),
                ),
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => failure_response(
                    &wait_envelope,
                    started.interrupted(codes::INSTANCE_GONE, read_only),
                ),
            };
            if !timed_out && let Some(ticket) = response_ticket.as_ref() {
                response_idempotency.record(ticket, &response, wall_clock_ms());
            }
            let in_flight = InFlightId::take(&worker_in_flight);
            answer_and_release(&response_writer, &response_codec, response, in_flight);
            // Answer out: shared slots back now, ours after the wait below.
            response_global_in_flight.fetch_sub(1, Ordering::AcqRel);
            if timed_out && let Some(ticket) = response_ticket.as_ref() {
                let settled = response_rx
                    .recv_timeout(settle_window)
                    .ok()
                    .map(|result| serialize_ui_result(&*contract, &wait_envelope, result));
                let acted = started.has_started();
                let at = wall_clock_ms();
                response_idempotency.settle(ticket, &wait_envelope, settled.as_ref(), acted, at);
            }
            response_slots.in_flight.fetch_sub(1, Ordering::AcqRel);
        });
    if spawn.is_err() {
        conn.slots.in_flight.fetch_sub(1, Ordering::AcqRel);
        authority.global_in_flight.fetch_sub(1, Ordering::AcqRel);
        let message = "response worker could not be created";
        let in_flight = InFlightId::take(&handoff);
        conn.busy(&envelope, message, in_flight);
        return;
    }

    let actor = matches!(prepared.dispatch, PreparedDispatch::Action(_))
        .then(|| Box::new(conn.actor.context(&prepared.envelope)));
    let ui_request = UiRequest {
        window_id: None,
        prepared,
        actor,
        connection_id: conn.actor.connection_id.clone(),
        grant_generation: authority.grant_generation,
        deadline,
        started: request_started,
        response: response_tx,
    };
    match authority.requests.try_send(ui_request) {
        Ok(()) => {
            (authority.wake)();
        }
        Err(TrySendError::Full(request)) => {
            let _ = request.response.try_send(Err(ControlError::known(
                codes::BACKPRESSURE,
                "application request queue is full",
                true,
            )));
        }
        Err(TrySendError::Disconnected(request)) => {
            let _ = request.response.try_send(Err(ControlError::known(
                codes::INSTANCE_GONE,
                "application request dispatcher is unavailable",
                true,
            )));
        }
    }
}

/// `events.wait`: resolve the position against the journal's published
/// bounds, answer at once if it is already behind, otherwise park on the
/// waiter manager — holding one global and one per-connection parked slot
/// and its request ID, nothing else — and run the bounded read through the
/// ordinary UI path when woken or timed out.
fn dispatch_parked_wait(prepared: PreparedRequest, wait: ParkedWait, conn: &Arc<Connection>) {
    let (authority, slots) = (&conn.authority, &conn.slots);
    let instance_id = authority.identity.instance_id.clone();
    let position = match resolve_event_read(
        &instance_id,
        wait.input.cursor.as_ref(),
        wait.input.start,
        authority.journal_signal.bounds(),
    ) {
        Ok(position) => position,
        Err(error) => {
            conn.answer(failure_response(&prepared.envelope, error), None);
            return;
        }
    };
    let target = position.next_sequence.get();
    let dropped_before = position.dropped_before;
    let read_input = EventsReadInput {
        cursor: Some(EventCursor {
            instance_id: instance_id.clone(),
            next_sequence: WireU64::new(target),
        }),
        start: None,
        limit: wait.input.limit,
    };
    let envelope = prepared.envelope.clone();
    let to_read = move |timed_out: bool| PreparedRequest {
        envelope: prepared.envelope,
        required_permissions: prepared.required_permissions,
        dispatch: PreparedDispatch::Ui(Box::new(EventsReadInvocation {
            input: read_input,
            timed_out,
            dropped_before,
        })),
    };
    if authority.journal_signal.next_sequence() > target {
        // Already behind the journal: no parking, just the read.
        // `events.wait` declares `Forbidden`, so no key survived `prepare`.
        dispatch_prepared(to_read(false), None, None, conn);
        return;
    }
    let full = "parked waiter capacity is full";
    if !try_reserve_in_flight(&slots.parked, CONTROL_MAX_PARKED_WAITERS_PER_CONNECTION) {
        let message = "this connection's parked waiter capacity is full";
        conn.busy(&envelope, message, None);
        return;
    }
    if !try_reserve_in_flight(&authority.parked_waiters, CONTROL_MAX_PARKED_WAITERS) {
        slots.parked.fetch_sub(1, Ordering::AcqRel);
        conn.busy(&envelope, full, None);
        return;
    }
    let (wake_tx, wake_rx) = bounded(1);
    let deadline = Instant::now() + Duration::from_millis(wait.input.timeout_ms);
    if authority
        .park
        .try_send(ParkedWaiter {
            target_sequence: target,
            deadline,
            wake: wake_tx,
            connection: Arc::clone(slots),
        })
        .is_err()
    {
        authority.parked_waiters.fetch_sub(1, Ordering::AcqRel);
        slots.parked.fetch_sub(1, Ordering::AcqRel);
        conn.busy(&envelope, full, None);
        return;
    }
    // Parked: the ID is in flight until the read is answered (contract §5.2).
    let in_flight = InFlightId::track(slots, &envelope.request_id);
    let thread_conn = Arc::clone(conn);
    let parked = envelope.clone();
    let spawned = thread::Builder::new()
        .name("quantick-control-wait".to_owned())
        .spawn(move || {
            let reason = wake_rx.recv().unwrap_or(WakeReason::Shutdown);
            let conn = thread_conn;
            conn.authority.parked_waiters.fetch_sub(1, Ordering::AcqRel);
            conn.slots.parked.fetch_sub(1, Ordering::AcqRel);
            match reason {
                // Nobody is listening: release the ID and write nothing.
                WakeReason::Disconnected => drop(in_flight),
                _ if conn.slots.closed.load(Ordering::Acquire) => drop(in_flight),
                WakeReason::Shutdown => {
                    let message = "local access was disabled while the wait was parked";
                    let in_flight = Some(in_flight);
                    conn.refuse(&parked, codes::INSTANCE_GONE, message, true, in_flight);
                }
                // Same read, same `Forbidden` declaration.
                WakeReason::Woken | WakeReason::TimedOut => {
                    let read = to_read(reason == WakeReason::TimedOut);
                    dispatch_prepared(read, None, Some(in_flight), &conn);
                }
            }
        });
    if spawned.is_err() {
        // The closure, its wake receiver and its `InFlightId` are gone, so
        // the manager's wake will fail harmlessly and the ID is released;
        // the slots are released here and the client hears the refusal
        // instead of waiting for a reply nobody would write.
        authority.parked_waiters.fetch_sub(1, Ordering::AcqRel);
        slots.parked.fetch_sub(1, Ordering::AcqRel);
        tracing::warn!(
            target: "quantick::control",
            event_code = "CONTROL_WAIT_THREAD_FAILED",
            "could not create a parked-wait thread"
        );
        let message = "parked-wait worker could not be created";
        conn.busy(&envelope, message, None);
    }
}

fn serialize_worker_result(
    contract: &dyn ServedContract,
    request: &RequestEnvelope,
    result: Result<serde_json::Value, ControlError>,
) -> ResponseEnvelope {
    match result {
        Ok(result) => validated_success(contract, request, None, Vec::new(), result),
        Err(error) => failure_response(request, error),
    }
}

fn serialize_ui_result(
    contract: &dyn ServedContract,
    request: &RequestEnvelope,
    execution: Result<UiReadExecution, ControlError>,
) -> ResponseEnvelope {
    match execution {
        Err(error) => failure_response(request, error),
        Ok(execution) => match execution.into_serialized() {
            Ok(serialized) => validated_success(
                contract,
                request,
                serialized.capture_revision,
                serialized.module_revisions,
                serialized.result,
            ),
            // The reason travels: work that happens after the application
            // thread can refuse for a reason the client can act on — a bundle
            // that does not fit its store answers `control.backpressure`, and
            // whether to retry is a different answer from "serialization
            // failed".
            Err(error) => failure_response(request, error),
        },
    }
}

fn validated_success(
    contract: &dyn ServedContract,
    request: &RequestEnvelope,
    capture_revision: Option<WireU64>,
    module_revisions: Vec<ModuleRevision>,
    result: serde_json::Value,
) -> ResponseEnvelope {
    let valid =
        contract.validate_output(&request.capability_id, request.capability_version, &result);
    if !valid {
        return failure_response(
            request,
            ControlError::known(
                codes::CAPABILITY_UNAVAILABLE,
                "observer handler returned data outside its declared schema",
                false,
            ),
        );
    }
    ResponseEnvelope {
        protocol_version: request.protocol_version,
        request_id: request.request_id.clone(),
        instance_id: request.instance_id.clone(),
        capture_revision,
        module_revisions,
        outcome: ResponseOutcome::Success { result },
        warnings: Vec::new(),
    }
}

fn send_handshake_rejection(stream: &mut TcpStream, codec: &BoundedCodec, error: ControlError) {
    if let Ok(frame) = codec.encode(FrameRole::Response, &HandshakeReply::Rejected { error }) {
        let _ = stream.write_all(&frame);
    }
    let _ = stream.shutdown(Shutdown::Both);
}

pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N], GatewayError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|error| GatewayError::Entropy(error.to_string()))?;
    Ok(bytes)
}

/// Entropy for one runtime identifier, as a control failure rather than a
/// string.
///
/// The evidence reads mint identifiers of their own, and an operating system
/// that cannot supply entropy has to refuse the request in the vocabulary the
/// client already handles — never with a guessable identifier.
pub fn runtime_id_bytes() -> Result<[u8; CONTROL_RUNTIME_ID_BYTES], ControlError> {
    random_bytes::<CONTROL_RUNTIME_ID_BYTES>().map_err(|error| {
        ControlError::known(
            codes::CAPABILITY_UNAVAILABLE,
            format!("secure identifier generation failed: {error}"),
            true,
        )
    })
}
