//! The rules the gateway keeps on its sockets — handshake, capacity, rate,
//! timeouts, idempotency of request IDs, parked waits and shutdown — proved
//! against a running gateway with no window behind it (`support`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use quantick_control::codec::{BoundedCodec, FrameRole};
use quantick_control::envelope::{RequestEnvelope, ResponseOutcome};
use quantick_control::error::codes;
use quantick_control::handshake::{
    BearerToken, CURRENT_PROTOCOL_VERSION, HandshakeRequest, ProtocolVersionRange,
};
use quantick_control::id::{
    CapabilityId, EventKind, IdempotencyKey, InstanceId, ModuleId, ProcessNonce, ProfileId,
    RequestId,
};
use quantick_control::limits::{
    CONTROL_CLIENT_BURST, CONTROL_MAX_CONNECTIONS, CONTROL_MAX_IN_FLIGHT_PER_CONNECTION,
    CONTROL_MAX_PARKED_WAITERS, CONTROL_MAX_PARKED_WAITERS_PER_CONNECTION,
    CONTROL_REQUEST_TIMEOUT_MS, CONTROL_WAIT_TIMEOUT_MAX_MS,
};
use quantick_control_host::authority::{DESCRIBE_CAPABILITY_ID, SNAPSHOT_CAPABILITY_ID};
use quantick_control_host::gateway_limits::GatewayLimits;
use quantick_control_host::journal::NewEvent;
use quantick_control_local::client::LocalClient;
use quantick_gateway::GatewayOptions;
use serde_json::json;
use support::{
    COUNT_CAPABILITY_ID, GATEWAY_TEST_WAIT, TestGateway, is_success, observer_options,
    observer_scopes, pause_one_request_interval, queue_of, response_error, success_result,
};

fn system_info() -> serde_json::Value {
    json!({ "scopes": ["system.info"] })
}

/// Connect with a descriptor the gateway must refuse, and report the refusal
/// code it answered with. A handshake that misses its deadline on a loaded
/// machine fails at the transport level with `control.instance_gone`, which
/// says nothing about the credential that was offered. That outcome is retried
/// a bounded number of times and, if it never clears, reported as the transport
/// failure it is — never as the wrong refusal code.
fn refused_handshake_code(
    credential: &str,
    descriptor: &quantick_control::descriptor::InstanceDescriptor,
) -> String {
    /// Enough attempts that a machine busy for a moment still gets its answer,
    /// few enough that a gateway which never answers stays loud.
    const ATTEMPTS: usize = 4;
    /// Long enough to outlast the scheduling hiccup that cost the last attempt,
    /// short enough that four of them do not dominate the test's runtime.
    const BACKOFF: Duration = Duration::from_millis(50);
    for attempt in 1..=ATTEMPTS {
        match LocalClient::connect(descriptor.clone(), &observer_options()) {
            Ok(_) => panic!("the gateway accepted {credential}, which it must refuse"),
            Err(error) if error.code.as_str() == codes::INSTANCE_GONE => {
                if attempt < ATTEMPTS {
                    std::thread::sleep(BACKOFF);
                }
            }
            Err(error) => return error.code.as_str().to_owned(),
        }
    }
    panic!(
        "the handshake offering {credential} never completed: all {ATTEMPTS} attempts failed at \
         the transport level with {}, so the gateway never stated a refusal reason",
        codes::INSTANCE_GONE
    );
}

#[test]
fn gateway_wrong_tokens_fail_closed() {
    let gateway = TestGateway::start("read", queue_of(8));
    let client = gateway.connect();
    let descriptor = client.descriptor().clone();

    let mut wrong_token = descriptor.clone();
    wrong_token.bearer_token = BearerToken::from_bytes([0xEE; 32]);
    assert_eq!(
        refused_handshake_code("a wrong bearer token", &wrong_token),
        codes::AUTH_FAILED
    );

    let mut wrong_instance = descriptor.clone();
    wrong_instance.instance_id = InstanceId::from_bytes([0xDD; 16]);
    assert_eq!(
        refused_handshake_code("a wrong instance id", &wrong_instance),
        codes::AUTH_FAILED
    );

    let mut wrong_nonce = descriptor.clone();
    wrong_nonce.process_nonce = ProcessNonce::from_bytes([0xCC; 16]);
    assert_eq!(
        refused_handshake_code("a wrong process nonce", &wrong_nonce),
        codes::AUTH_FAILED
    );

    let mut non_overlapping_version = descriptor;
    non_overlapping_version.protocol_versions =
        ProtocolVersionRange::new(CURRENT_PROTOCOL_VERSION + 1, CURRENT_PROTOCOL_VERSION + 1)
            .unwrap();
    assert_eq!(
        refused_handshake_code(
            "a protocol range this build does not speak",
            &non_overlapping_version
        ),
        codes::VERSION_UNSUPPORTED
    );
}

#[test]
fn gateway_full_queue_returns_backpressure_without_draining_on_the_socket_thread() {
    let mut gateway = TestGateway::start("backpressure", queue_of(1));
    let mut client = gateway.connect();
    let first = client.send(SNAPSHOT_CAPABILITY_ID, system_info()).unwrap();
    gateway.wait_for_queued(1);
    let second = client.send(SNAPSHOT_CAPABILITY_ID, system_info()).unwrap();
    let rejected = client.read().unwrap();
    assert_eq!(rejected.request_id, second);
    assert_eq!(response_error(&rejected).code.as_str(), codes::BACKPRESSURE);
    assert!(response_error(&rejected).retryable);

    gateway.frame();
    let completed = client.read().unwrap();
    assert_eq!(completed.request_id, first);
    assert!(is_success(&completed));
}

#[test]
fn gateway_request_timeout_is_structured_and_late_ui_work_is_discarded() {
    let mut gateway = TestGateway::start(
        "timeout",
        GatewayLimits {
            request_timeout: Duration::from_millis(50),
            ..queue_of(4)
        },
    );
    let mut client = gateway.connect();

    client.send(SNAPSHOT_CAPABILITY_ID, system_info()).unwrap();
    gateway.wait_for_queued(1);
    let response = client.read().unwrap();
    assert_eq!(response_error(&response).code.as_str(), codes::TIMEOUT);
    assert!(response_error(&response).retryable);

    // Application frames take the late request off the queue. How many frames
    // that takes is the frame budget's business, not this test's (#430).
    gateway.drain();
    // And the late work is discarded: nothing answers the request a second
    // time.
    assert!(
        !client.reply_pending(Duration::from_millis(100)),
        "a request already answered with a timeout is not answered again"
    );
}

#[test]
fn gateway_connection_and_rate_limits_return_stable_backpressure() {
    let gateway = TestGateway::start(
        "limits",
        GatewayLimits {
            request_timeout: Duration::from_millis(CONTROL_REQUEST_TIMEOUT_MS),
            max_connections: 1,
            ..queue_of(4)
        },
    );
    let mut client = gateway.connect();
    let descriptor = client.descriptor().clone();
    let connection_error = LocalClient::connect(descriptor, &observer_options()).unwrap_err();
    assert_eq!(connection_error.code.as_str(), codes::BACKPRESSURE);

    let request_count = usize::try_from(CONTROL_CLIENT_BURST).unwrap() * 2;
    for _ in 0..request_count {
        client.send("unknown.read", json!({})).unwrap();
    }
    let mut rate_limited = 0usize;
    for _ in 0..request_count {
        let response = client.read().unwrap();
        if let ResponseOutcome::Failure { error } = response.outcome
            && error.code.as_str() == codes::BACKPRESSURE
            && error.message.contains("rate limit")
        {
            rate_limited += 1;
        }
    }
    assert!(rate_limited > 0);
}

#[test]
fn gateway_shutdown_unblocks_a_half_open_handshake() {
    let mut gateway = TestGateway::start("half-open", queue_of(4));
    let descriptor = gateway.descriptor();
    let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, descriptor.port)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    std::thread::sleep(Duration::from_millis(20));

    gateway.shutdown();
    assert!(!gateway.descriptor_path().exists());
    let mut byte = [0u8; 1];
    match socket.read(&mut byte) {
        Ok(0) => {}
        Err(error)
            if !matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) => {}
        result => panic!("half-open client was not closed during shutdown: {result:?}"),
    }
}

#[test]
fn gateway_shutdown_removes_discovery_and_stale_descriptors_are_stable_errors() {
    let mut gateway = TestGateway::start("shutdown", queue_of(4));
    let discovery =
        quantick_control_local::client::discover_in(gateway.directory(), &observer_options())
            .unwrap();
    let stale_descriptor = discovery.clients[0].descriptor().clone();
    let mut client = discovery.select(None).unwrap();

    gateway.shutdown();
    assert!(!gateway.descriptor_path().exists());
    let stale = LocalClient::connect(stale_descriptor, &observer_options()).unwrap_err();
    assert_eq!(stale.code.as_str(), codes::INSTANCE_GONE);
    let closed = client
        .invoke(DESCRIBE_CAPABILITY_ID, json!({}))
        .unwrap_err();
    assert_eq!(closed.code.as_str(), codes::INSTANCE_GONE);
}

#[test]
fn gateway_refuses_a_request_before_the_handshake_and_closes() {
    let mut gateway = TestGateway::start("first-frame", queue_of(4));
    let descriptor = gateway.descriptor();
    // ADR 0001 §2: literal IPv4 loopback on an OS-assigned port, and the
    // descriptor says exactly that.
    assert_eq!(descriptor.host, "127.0.0.1");
    assert_ne!(descriptor.port, 0);

    let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, descriptor.port)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let request = RequestEnvelope {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        request_id: RequestId::new("before-handshake").unwrap(),
        instance_id: descriptor.instance_id.clone(),
        capability_id: CapabilityId::new(DESCRIBE_CAPABILITY_ID).unwrap(),
        capability_version: 1,
        expected_revisions: Vec::new(),
        idempotency_key: None,
        dry_run: false,
        reason: None,
        payload: json!({}),
    };
    let frame = BoundedCodec::default()
        .encode(FrameRole::Request, &request)
        .unwrap();
    socket.write_all(&frame).unwrap();
    let reply = BoundedCodec::handshake()
        .read_handshake_reply(&mut socket)
        .unwrap();
    let error = reply.into_accepted().unwrap_err();
    assert_eq!(error.code.as_str(), codes::INVALID_REQUEST);
    let mut byte = [0u8; 1];
    assert!(
        matches!(socket.read(&mut byte), Ok(0) | Err(_)),
        "the connection must close after a rejected first frame"
    );
    gateway.frame();
    assert_eq!(gateway.served(), 0, "no capability ran");
}

#[test]
fn gateway_revoking_one_client_closes_it_and_keeps_serving_others() {
    let mut gateway = TestGateway::start("revoke", queue_of(4));
    let mut client = gateway.connect();
    let ids = gateway.wait_for_connections(1);
    assert_eq!(ids.len(), 1, "the connected client is listed");

    gateway.revoke(ids[0].clone());
    // The accept loop closes the socket off the UI thread, and says so.
    assert!(gateway.wait_for_connections(0).is_empty());
    // A revoked client cannot complete another read.
    let mut revoked = false;
    for _ in 0..100 {
        if client.invoke(DESCRIBE_CAPABILITY_ID, json!({})).is_err() {
            revoked = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(revoked, "a revoked client loses its connection");

    let mut fresh = gateway.connect();
    assert!(is_success(
        &fresh.invoke(DESCRIBE_CAPABILITY_ID, json!({})).unwrap()
    ));
}

/// Whether the gateway answered "the buffered-response budget is busy". That
/// refusal is about a budget every connection shares, and the gateway marks it
/// retryable: it never means the client that asked was stalled.
fn is_retryable_backpressure(outcome: &ResponseOutcome) -> bool {
    match outcome {
        ResponseOutcome::Failure { error } => {
            error.code.as_str() == codes::BACKPRESSURE && error.retryable
        }
        ResponseOutcome::Success { .. } => false,
    }
}

/// Ask the gateway for a worker-side read and return the outcome it answered
/// with, once the buffered-response slots the previous requests held have been
/// released.
///
/// A response thread releases its global slot after it has written its reply,
/// which is a moment later than the frame that answered it. A read that lands
/// inside that moment is refused with a retryable `control.backpressure`: "the
/// budget is busy", never "this client is stalled". Asking again inside a
/// bounded budget is therefore a wait, not a softened assertion — a gateway a
/// stalled client really did stall never clears, and the caller still asserts
/// a success. The retries are paced by the connection's rate limit (#427).
fn worker_side_read_past_the_unread_replies(client: &mut LocalClient) -> ResponseOutcome {
    let deadline = Instant::now() + GATEWAY_TEST_WAIT;
    loop {
        let outcome = client
            .invoke(DESCRIBE_CAPABILITY_ID, json!({}))
            .unwrap()
            .outcome;
        if !is_retryable_backpressure(&outcome) {
            return outcome;
        }
        assert!(
            Instant::now() < deadline,
            "the buffered-response budget never freed a slot for a worker-side read within \
             {GATEWAY_TEST_WAIT:?}: {outcome:?}"
        );
        pause_one_request_interval();
    }
}

#[test]
fn gateway_a_client_that_never_reads_does_not_stall_another() {
    let mut gateway = TestGateway::start("stalled-reader", queue_of(16));
    let mut stalled = gateway.connect();
    let mut live = gateway.connect();
    for _ in 0..CONTROL_MAX_IN_FLIGHT_PER_CONNECTION {
        stalled.send(SNAPSHOT_CAPABILITY_ID, system_info()).unwrap();
    }
    // Wait for the whole backlog to be queued before asking anything else of
    // the gateway, so the interleaving below is established rather than raced.
    gateway.wait_for_at_least_queued(CONTROL_MAX_IN_FLIGHT_PER_CONNECTION);
    // With that backlog queued and unanswered, the other client is answered
    // either way: served if the shared buffered-response budget still has a
    // slot, refused retryably if the backlog took them all. Being left to wait
    // on a client that never reads is not among the outcomes.
    let under_backlog = live
        .invoke(DESCRIBE_CAPABILITY_ID, json!({}))
        .unwrap()
        .outcome;
    assert!(
        matches!(under_backlog, ResponseOutcome::Success { .. })
            || is_retryable_backpressure(&under_backlog),
        "a queued backlog answers the live client, with a read or with a retryable refusal: \
         {under_backlog:?}"
    );
    // Answer the backlog, so that what stalls the gateway from here on is the
    // thing this test is named after: replies sitting unread in a client's
    // socket, rather than requests still waiting to be served.
    gateway.drain();
    // A worker-side read is answered without the frame loop and without the
    // stalled client's replies ever being read.
    let outcome = worker_side_read_past_the_unread_replies(&mut live);
    assert!(
        matches!(outcome, ResponseOutcome::Success { .. }),
        "the live client's worker-side read succeeds: {outcome:?}"
    );
    // A UI-side read completes while the stalled client's replies sit unread
    // in its socket.
    let request_id = live.send(SNAPSHOT_CAPABILITY_ID, system_info()).unwrap();
    gateway.wait_for_queued(1);
    gateway.drain();
    let response = live.read().unwrap();
    assert_eq!(response.request_id, request_id);
    assert!(is_success(&response), "{response:?}");
}

#[test]
fn gateway_a_half_written_frame_does_not_hold_the_connection() {
    let gateway = TestGateway::start(
        "half-frame",
        GatewayLimits {
            request_timeout: Duration::from_millis(50),
            max_connections: CONTROL_MAX_CONNECTIONS,
            ..queue_of(4)
        },
    );
    let descriptor = gateway.descriptor();
    let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, descriptor.port)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let codec = BoundedCodec::handshake();
    let request = HandshakeRequest {
        protocol_versions: descriptor.protocol_versions,
        instance_id: descriptor.instance_id.clone(),
        client_name: "half writer".to_owned(),
        client_version: "0".to_owned(),
        bearer_token: descriptor.bearer_token.clone(),
        requested_profile: ProfileId::new("observer").unwrap(),
        requested_scopes: observer_scopes(),
    };
    socket
        .write_all(&codec.encode(FrameRole::Request, &request).unwrap())
        .unwrap();
    codec
        .read_handshake_reply(&mut socket)
        .unwrap()
        .into_accepted()
        .unwrap();

    // A header promising 64 bytes, then silence.
    socket.write_all(&64u32.to_be_bytes()).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut closed = false;
    let mut byte = [0u8; 1];
    while Instant::now() < deadline {
        match socket.read(&mut byte) {
            Ok(0) => {
                closed = true;
                break;
            }
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => {
                closed = true;
                break;
            }
        }
    }
    assert!(
        closed,
        "a frame that never completes must not hold the connection open"
    );
}

#[test]
fn gateway_rejects_a_duplicate_request_id_while_the_first_is_in_flight() {
    let mut gateway = TestGateway::start("duplicate-id", queue_of(4));
    let mut client = gateway.connect();
    let first = client
        .send_with_request_id(
            RequestId::new("twice").unwrap(),
            SNAPSHOT_CAPABILITY_ID,
            1,
            system_info(),
            None,
        )
        .unwrap();
    gateway.wait_for_queued(1);
    client
        .send_with_request_id(
            RequestId::new("twice").unwrap(),
            SNAPSHOT_CAPABILITY_ID,
            1,
            system_info(),
            None,
        )
        .unwrap();
    // The duplicate is refused at once, before the first has been served.
    let rejected = client.read().unwrap();
    assert_eq!(rejected.request_id, first);
    assert_eq!(
        response_error(&rejected).code.as_str(),
        codes::INVALID_REQUEST
    );
    // Frames serve the first; how many that takes is the frame budget's
    // business (#430).
    gateway.drain();
    let served = client.read().unwrap();
    assert_eq!(served.request_id, first);
    assert!(is_success(&served));
}

fn parked_wait(timeout_ms: u64) -> serde_json::Value {
    json!({ "start": "latest", "timeout_ms": timeout_ms })
}

#[test]
fn gateway_wait_for_change_times_out_cleanly_and_parked_slots_are_bounded() {
    let mut gateway = TestGateway::start("wait-timeout", queue_of(8));
    let mut client = gateway.connect();
    let wait_id = client.send("events.wait", parked_wait(100)).unwrap();
    // Nothing happens; the waiter times out, then its bounded read enters
    // the queue and a frame serves it.
    let reply = gateway
        .serve_until_reply(&mut client)
        .expect("the timed-out wait was answered");
    assert_eq!(reply.request_id, wait_id);
    let page = success_result(&reply);
    assert_eq!(page["timed_out"], true);
    assert!(page["events"].as_array().unwrap().is_empty());
    assert!(page["next_cursor"]["next_sequence"].is_string());

    // One connection holds at most its share of the parked slots: the
    // overflow is refused with backpressure, at once, while the others
    // stay parked.
    let mut ids = Vec::new();
    for _ in 0..(CONTROL_MAX_PARKED_WAITERS_PER_CONNECTION + 1) {
        ids.push(client.send("events.wait", parked_wait(30_000)).unwrap());
    }
    let refused = client.read().unwrap();
    assert_eq!(
        refused.request_id,
        ids[CONTROL_MAX_PARKED_WAITERS_PER_CONNECTION]
    );
    assert_eq!(response_error(&refused).code.as_str(), codes::BACKPRESSURE);
    assert!(response_error(&refused).retryable);

    // Other connections fill the rest of the global slots; the first wait
    // past them is refused too, whoever sends it.
    let mut others = Vec::new();
    for _ in 1..(CONTROL_MAX_PARKED_WAITERS / CONTROL_MAX_PARKED_WAITERS_PER_CONNECTION) {
        let mut other = gateway.connect();
        for _ in 0..CONTROL_MAX_PARKED_WAITERS_PER_CONNECTION {
            other.send("events.wait", parked_wait(30_000)).unwrap();
        }
        // Its own overflow is refused at once by the per-connection cap,
        // which also proves the ones before it are parked before the next
        // connection sends — the reader handles a connection's requests in
        // order.
        let overflow = other.send("events.wait", parked_wait(30_000)).unwrap();
        let refused = other.read().unwrap();
        assert_eq!(refused.request_id, overflow);
        assert_eq!(response_error(&refused).code.as_str(), codes::BACKPRESSURE);
        others.push(other);
    }
    let mut late = gateway.connect();
    late.send("events.wait", parked_wait(30_000)).unwrap();
    let refused = late.read().unwrap();
    assert_eq!(response_error(&refused).code.as_str(), codes::BACKPRESSURE);

    // A client that goes away releases its parked slots at the manager's
    // next pass instead of holding them to the deadline: the late client's
    // wait now parks, and times out into a page.
    drop(client);
    let mut outcome = None;
    for _ in 0..40 {
        let late_id = late.send("events.wait", parked_wait(100)).unwrap();
        let reply = gateway
            .serve_until_reply(&mut late)
            .expect("the late wait was answered one way or the other");
        assert_eq!(reply.request_id, late_id);
        if is_success(&reply) {
            outcome = Some(reply);
            break;
        }
        assert_eq!(response_error(&reply).code.as_str(), codes::BACKPRESSURE);
        std::thread::sleep(Duration::from_millis(50));
    }
    let page = success_result(&outcome.expect("the released slots admitted the late wait"));
    assert_eq!(page["timed_out"], true);
}

#[test]
fn gateway_rejects_a_duplicate_request_id_while_a_wait_is_parked() {
    let mut gateway = TestGateway::start("wait-duplicate-id", queue_of(8));
    let mut client = gateway.connect();
    let request_id = RequestId::new("parked-1").unwrap();
    client
        .send_with_request_id(request_id.clone(), "events.wait", 1, parked_wait(300), None)
        .unwrap();
    // The same ID while the wait is parked: refused, never answered twice.
    client
        .send_with_request_id(
            request_id.clone(),
            DESCRIBE_CAPABILITY_ID,
            1,
            json!({}),
            None,
        )
        .unwrap();
    let refused = client.read().unwrap();
    assert_eq!(refused.request_id, request_id);
    assert_eq!(
        response_error(&refused).code.as_str(),
        codes::INVALID_REQUEST
    );
    // The wait itself completes as usual, and the ID is free again.
    let page = gateway
        .serve_until_reply(&mut client)
        .expect("the parked wait was answered");
    assert_eq!(page.request_id, request_id);
    assert_eq!(success_result(&page)["timed_out"], true);
    // Free again, the moment the answer is read: the wait's answer released
    // the ID before it was written (#425), so this reuse is sent once, with
    // no wait, and an ID the gateway had not released fails here (#411).
    client
        .send_with_request_id(
            request_id.clone(),
            DESCRIBE_CAPABILITY_ID,
            1,
            json!({}),
            None,
        )
        .unwrap();
    let reused = client.read().unwrap();
    assert_eq!(reused.request_id, request_id);
    assert!(
        is_success(&reused),
        "the ID is free once the wait is answered: {:?}",
        reused.outcome
    );
}

/// #425: an answer releases its request ID before it is written, so a client
/// that has read the answer may reuse the ID at once. The gateway reports
/// whether the ID was still in flight just before the answer's frame was
/// written, and the thread that wrote it is held right after the write,
/// which is where a preempted thread used to sit with the ID still in
/// flight: the reuse sent the moment the answer is read must be admitted.
#[test]
fn a_client_that_reads_its_answer_can_reuse_the_request_id_at_once() {
    let request_id = RequestId::new("reused").unwrap();
    let (written_tx, written) = crossbeam_channel::bounded(1);
    let (release, released) = crossbeam_channel::bounded::<()>(1);
    let held = Arc::new(AtomicBool::new(false));
    let hold = {
        let request_id = request_id.clone();
        // Only the first answer under this ID is held; the reuse's own answer
        // passes through.
        move |answered: &RequestId, in_flight_when_written: bool| {
            if *answered == request_id && !held.swap(true, Ordering::AcqRel) {
                let _ = written_tx.send(in_flight_when_written);
                let _ = released.recv_timeout(GATEWAY_TEST_WAIT);
            }
        }
    };
    let mut gateway = TestGateway::start_with(
        "reuse-at-once",
        GatewayOptions {
            limits: queue_of(4),
            answer_written: Some(Arc::new(hold)),
            ..GatewayOptions::default()
        },
    );
    let mut client = gateway.connect();

    // A read the application thread serves: its response worker writes the
    // answer, then is held.
    client
        .send_with_request_id(
            request_id.clone(),
            SNAPSHOT_CAPABILITY_ID,
            1,
            system_info(),
            None,
        )
        .unwrap();
    gateway.wait_for_queued(1);
    gateway.drain();
    let answer = client.read().unwrap();
    assert_eq!(answer.request_id, request_id);
    assert!(
        is_success(&answer),
        "the first request is answered: {:?}",
        answer.outcome
    );
    let in_flight_when_written = written
        .recv_timeout(GATEWAY_TEST_WAIT)
        .expect("the thread that wrote the answer is held after its write");
    assert!(
        !in_flight_when_written,
        "the ID was released before its answer's frame was written"
    );

    // The reuse, sent the moment the answer is read, while that thread is
    // still held.
    client
        .send_with_request_id(
            request_id.clone(),
            DESCRIBE_CAPABILITY_ID,
            1,
            json!({}),
            None,
        )
        .unwrap();
    let reused = client.read().unwrap();
    assert_eq!(reused.request_id, request_id);
    assert!(
        is_success(&reused),
        "a client that has read its answer may reuse the ID at once: {:?}",
        reused.outcome
    );

    release.send(()).unwrap();
}

#[test]
fn a_parked_wait_holds_no_ui_slot_and_wakes_on_an_append() {
    let mut gateway = TestGateway::start("wait-wakes", queue_of(8));
    let mut waiter = gateway.connect();
    let mut reader = gateway.connect();
    // The longest timeout the gateway grants: a wait that times out before
    // the append below turns a slow host into a wrong page.
    let wait = json!({ "start": "latest", "timeout_ms": CONTROL_WAIT_TIMEOUT_MAX_MS });
    let wait_id = waiter.send("events.wait", wait).unwrap();
    // The reader handles a connection's requests in order, so the describe's
    // answer proves the wait before it has parked.
    let described = waiter.invoke(DESCRIBE_CAPABILITY_ID, json!({})).unwrap();
    assert!(is_success(&described), "{described:?}");
    assert_eq!(
        gateway.queued(),
        0,
        "a parked wait holds no UI request slot"
    );

    // A read on another connection is served while the wait is parked.
    let snapshot_id = reader.send(SNAPSHOT_CAPABILITY_ID, system_info()).unwrap();
    let snapshot = gateway
        .serve_until_reply(&mut reader)
        .expect("the concurrent read was answered");
    assert_eq!(snapshot.request_id, snapshot_id);
    assert!(is_success(&snapshot), "{snapshot:?}");

    gateway.append_event(NewEvent {
        module_id: ModuleId::new("attention").unwrap(),
        kind: EventKind::new("attention.mark.created").unwrap(),
        actor: None,
        payload: json!({ "target_source": "pointer" }),
    });
    let page = gateway
        .serve_until_reply(&mut waiter)
        .expect("the append woke the parked wait");
    assert_eq!(page.request_id, wait_id);
    let result = success_result(&page);
    assert_eq!(result["timed_out"], false);
    let events = result["events"].as_array().expect("a page of events");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["kind"], "attention.mark.created");
    assert_eq!(events[0]["payload"]["target_source"], "pointer");
}

fn send_count(client: &mut LocalClient, request_id: &str) -> RequestId {
    let key = IdempotencyKey::new("count-key-1".to_owned()).unwrap();
    client
        .send_with_request_id(
            RequestId::new(request_id).unwrap(),
            COUNT_CAPABILITY_ID,
            1,
            json!({}),
            Some(key),
        )
        .unwrap()
}

#[test]
fn an_observer_is_refused_an_action_that_describe_still_lists() {
    let gateway = TestGateway::start_cockpit("observer-action", queue_of(4));
    let mut client = gateway.connect();
    let refused = client.invoke(COUNT_CAPABILITY_ID, json!({})).unwrap();
    assert_eq!(
        response_error(&refused).code.as_str(),
        codes::PERMISSION_DENIED
    );
    assert_eq!(gateway.acted(), 0);
    let described = success_result(&client.invoke(DESCRIBE_CAPABILITY_ID, json!({})).unwrap());
    let ids: Vec<&str> = (described["capabilities"].as_array().unwrap().iter())
        .map(|capability| capability["id"].as_str().unwrap())
        .collect();
    for listed in [COUNT_CAPABILITY_ID, "events.read", "events.wait"] {
        assert!(ids.contains(&listed), "`{listed}` is discoverable: {ids:?}");
    }
}

/// The retry a client sends *because* the first call has not answered. The
/// record is written on the response worker after the reader moved on, so
/// without a key held for the dispatch both calls would act.
#[test]
fn a_retry_that_races_its_own_first_call_is_refused_rather_than_acted_on() {
    let mut gateway = TestGateway::start_cockpit("idempotency-race", queue_of(4));
    let mut client = gateway.connect_cockpit();
    let first = send_count(&mut client, "first");
    gateway.wait_for_queued(1);
    let second = send_count(&mut client, "second");

    // Refused at once, before the first has been served.
    let refused = client.read().unwrap();
    assert_eq!(refused.request_id, second);
    assert_eq!(
        response_error(&refused).code.as_str(),
        codes::REQUEST_IN_PROGRESS
    );
    assert!(
        !response_error(&refused).retryable,
        "an in-flight refusal cannot promise that a future retry will find a retained result"
    );

    gateway.drain();
    let served = client.read().unwrap();
    assert_eq!(served.request_id, first);
    assert!(is_success(&served), "{served:?}");
    assert_eq!(gateway.acted(), 1, "the race acted once, not twice");
}

/// A keyed call refused on its own deadline cannot have acted, so the
/// response worker's settle window gives its key back and the retry acts.
#[test]
fn a_keyed_call_that_expired_before_the_application_saw_it_leaves_its_key_free() {
    // One window serves both calls: the first must outlive it, the retry must
    // not. 50 ms let a loaded machine expire the retry too (#410).
    let mut gateway = TestGateway::start_cockpit(
        "idempotency-settle",
        GatewayLimits {
            request_timeout: Duration::from_millis(750),
            ..queue_of(4)
        },
    );
    let mut client = gateway.connect_cockpit();
    // Sent and left alone: the response worker's own timer answers it, and a
    // loaded machine can wake that thread after the client's read timeout.
    let first = send_count(&mut client, "first");
    let patience = u64::try_from(GATEWAY_TEST_WAIT.as_millis()).unwrap();
    let expired = client.read_with_extra_patience(patience).unwrap();
    assert_eq!(expired.request_id, first);
    assert_eq!(response_error(&expired).code.as_str(), codes::TIMEOUT);
    assert!(response_error(&expired).retryable);
    // The frame finally drains it and refuses it on its deadline.
    gateway.drain();
    assert_eq!(
        gateway.acted(),
        0,
        "a call refused on its deadline did not act"
    );

    // Each retry is served as soon as it is queued, so its own deadline is
    // rarely spent waiting. An in-flight refusal means the window is open; a
    // timeout means a loaded machine let the retry's own deadline lapse too
    // (#410). Neither is the answer this waits for, so try again.
    let deadline = Instant::now() + GATEWAY_TEST_WAIT;
    let mut attempt = 0;
    let answered = loop {
        attempt += 1;
        let sent = send_count(&mut client, &format!("retry-{attempt}"));
        let response = gateway
            .serve_until_reply(&mut client)
            .unwrap_or_else(|| panic!("no answer to retry-{attempt}"));
        assert_eq!(response.request_id, sent);
        let try_again = !is_success(&response)
            && [codes::REQUEST_IN_PROGRESS, codes::TIMEOUT]
                .contains(&response_error(&response).code.as_str());
        if !try_again {
            break response;
        }
        assert!(Instant::now() < deadline, "the settle window never closed");
        pause_one_request_interval();
    };
    assert!(
        is_success(&answered),
        "the retry acts, because the call it retries never did: {answered:?}"
    );
    assert_eq!(gateway.acted(), 1, "exactly one run, made by the retry");
}
