//! The adapter end to end against a second implementation of the gateway
//! side: a loopback listener that publishes a real descriptor, accepts the
//! contract's handshake with the reference registry as its profile authority,
//! and answers framed requests with canned observer documents. The real
//! discovery, the real `LocalClient`, the real `LocalLink` and the real
//! `McpServer` run over it — only the application is replaced.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod scratch {
    quantick_test_support::scratch!();
}

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write as _,
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

use quantick_control::{
    codec::{BoundedCodec, CodecError, FrameRole},
    descriptor::{
        INSTANCE_DESCRIPTOR_HOST, INSTANCE_DESCRIPTOR_TRANSPORT, INSTANCE_DESCRIPTOR_VERSION,
        InstanceDescriptor,
    },
    envelope::{RequestEnvelope, ResponseEnvelope, ResponseOutcome},
    error::{ControlError, codes},
    fake::reference_registry,
    handshake::{
        BearerToken, CURRENT_PROTOCOL_VERSION, HandshakeGrant, HandshakeReply, ProtocolLimits,
        ProtocolVersionRange, accept_handshake,
    },
    id::{ConnectionId, InstanceId, PermissionId, PrincipalId, ProcessNonce, ProfileId},
    wire::WireU64,
};
use quantick_control_local::{
    client::ConnectOptions,
    discovery::{PublishedDescriptor, publish_descriptor_in},
};
use quantick_mcp::{link::LocalLink, server::McpServer, tools};
use serde_json::{Value, json};

/// One fake instance: a listener, its published descriptor, and the thread
/// that serves connections until `stop` is raised.
struct FakeGateway {
    instance_id: InstanceId,
    stop: Arc<AtomicBool>,
    _published: PublishedDescriptor,
    port: u16,
    actions: Arc<AtomicUsize>,
}

impl FakeGateway {
    fn start(directory: &Path, seed: u8, published_at_unix_ms: i64) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let instance_id = InstanceId::from_bytes([seed; 16]);
        let process_nonce = ProcessNonce::from_bytes([seed.wrapping_add(1); 16]);
        let token = BearerToken::from_bytes([seed.wrapping_add(2); 32]);
        let descriptor = InstanceDescriptor {
            descriptor_version: INSTANCE_DESCRIPTOR_VERSION,
            instance_id: instance_id.clone(),
            process_nonce: process_nonce.clone(),
            process_id: std::process::id(),
            process_started_at_unix_ms: i64::MAX,
            application_version: "0.1.0-fake".to_owned(),
            application_commit: "fake".to_owned(),
            protocol_versions: ProtocolVersionRange::new(
                CURRENT_PROTOCOL_VERSION,
                CURRENT_PROTOCOL_VERSION,
            )
            .unwrap(),
            transport: INSTANCE_DESCRIPTOR_TRANSPORT.to_owned(),
            host: INSTANCE_DESCRIPTOR_HOST.to_owned(),
            port,
            bearer_token: token.clone(),
            published_at_unix_ms,
        };
        let published = publish_descriptor_in(directory, &descriptor).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let serving_stop = Arc::clone(&stop);
        let serving_id = instance_id.clone();
        let actions = Arc::new(AtomicUsize::new(0));
        let serving_actions = Arc::clone(&actions);
        thread::spawn(move || {
            while !serving_stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let id = serving_id.clone();
                        let nonce = process_nonce.clone();
                        let token = token.clone();
                        let actions = Arc::clone(&serving_actions);
                        thread::spawn(move || serve_connection(stream, id, nonce, token, actions));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            instance_id,
            stop,
            _published: published,
            port,
            actions,
        }
    }
}

impl Drop for FakeGateway {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Nudge a blocked accept loop, then let the descriptor remove itself.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
    }
}

fn serve_connection(
    mut stream: TcpStream,
    instance_id: InstanceId,
    process_nonce: ProcessNonce,
    token: BearerToken,
    actions: Arc<AtomicUsize>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let handshake_codec = BoundedCodec::handshake();
    let Ok(request) = handshake_codec.read_handshake_request(&mut stream) else {
        return;
    };
    let registry = reference_registry().unwrap();
    let grant = HandshakeGrant {
        protocol_versions: ProtocolVersionRange::new(
            CURRENT_PROTOCOL_VERSION,
            CURRENT_PROTOCOL_VERSION,
        )
        .unwrap(),
        instance_id: instance_id.clone(),
        process_nonce,
        bearer_token: token,
        connection_id: ConnectionId::from_bytes([7; 16]),
        principal_id: PrincipalId::from_bytes([8; 16]),
        application_version: "0.1.0-fake".to_owned(),
        application_commit: "fake".to_owned(),
        profile_ceiling: ProfileId::new("observer").unwrap(),
        granted_scopes: BTreeSet::from([PermissionId::new("observe").unwrap()]),
        limits: ProtocolLimits::default(),
    };
    let reply = match accept_handshake(&request, &grant, &registry) {
        Ok(accepted) => HandshakeReply::Accepted(accepted),
        Err(error) => HandshakeReply::Rejected { error },
    };
    let accepted = matches!(reply, HandshakeReply::Accepted(_));
    let frame = handshake_codec.encode(FrameRole::Response, &reply).unwrap();
    if stream.write_all(&frame).is_err() || !accepted {
        return;
    }
    let codec = BoundedCodec::default();
    let mut keyed = BTreeMap::new();
    loop {
        let request = match codec.read_request(&mut stream) {
            Ok(request) => request,
            Err(CodecError::IdleTimeout) => continue,
            Err(_) => return,
        };
        let outcome = keyed_answer(&instance_id, &request, &actions, &mut keyed);
        // Close the actual socket after executing but before encoding a reply.
        if request.payload.get("drop_reply").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let response = ResponseEnvelope {
            protocol_version: request.protocol_version,
            request_id: request.request_id.clone(),
            instance_id: instance_id.clone(),
            capture_revision: Some(WireU64::new(1)),
            module_revisions: Vec::new(),
            outcome,
            warnings: Vec::new(),
        };
        let frame = codec.encode(FrameRole::Response, &response).unwrap();
        if stream.write_all(&frame).is_err() {
            return;
        }
    }
}

/// A capability the fake registers twice, the way `layout.pane.resize` kept
/// version 1 when version 2 arrived: one registry row per version.
const VERSIONED_CAPABILITY: &str = "layout.pane.resize";

fn keyed_answer(
    instance_id: &InstanceId,
    request: &RequestEnvelope,
    actions: &AtomicUsize,
    keyed: &mut BTreeMap<String, (u32, Value, ResponseOutcome)>,
) -> ResponseOutcome {
    if let Some(key) = &request.idempotency_key {
        if request.capability_id.as_str() != VERSIONED_CAPABILITY {
            return ResponseOutcome::Failure {
                error: ControlError::invalid_request("this capability forbids a key"),
            };
        }
        if let Some((version, payload, outcome)) = keyed.get(key.as_str()) {
            return if *version == request.capability_version && *payload == request.payload {
                outcome.clone()
            } else {
                ResponseOutcome::Failure {
                    error: ControlError::idempotency_conflict(),
                }
            };
        }
    }
    let mut outcome = answer(instance_id, request);
    if request.capability_id.as_str() == VERSIONED_CAPABILITY
        && matches!(outcome, ResponseOutcome::Success { .. })
    {
        actions.fetch_add(1, Ordering::AcqRel);
    }
    if let ResponseOutcome::Success { result } = &mut outcome {
        result["actions"] = json!(actions.load(Ordering::Acquire));
        result["idempotency_key"] = json!(request.idempotency_key);
    }
    if let Some(key) = &request.idempotency_key {
        keyed.insert(
            key.as_str().to_owned(),
            (
                request.capability_version,
                request.payload.clone(),
                outcome.clone(),
            ),
        );
    }
    outcome
}

fn answer(instance_id: &InstanceId, request: &RequestEnvelope) -> ResponseOutcome {
    // Keyed on the version as well as the ID, as the real registry is: a
    // version it does not register is refused, never answered by another.
    match (request.capability_id.as_str(), request.capability_version) {
        (tools::DESCRIBE_CAPABILITY, 1) => ResponseOutcome::Success {
            result: json!({
                "instance_id": instance_id,
                "application_version": "0.1.0-fake",
                "capabilities": [
                    { "id": tools::DESCRIBE_CAPABILITY, "version": 1, "title": "Describe", "description": "Report the instance", "module": "control", "read_only": true, "availability": {"status": "available"} },
                    { "id": tools::SNAPSHOT_CAPABILITY, "version": 1, "title": "Snapshot", "description": "Coherent capture", "module": "snapshot", "read_only": true, "availability": {"status": "available"} },
                    { "id": VERSIONED_CAPABILITY, "version": 2, "title": "Resize a pane", "description": "Answers an exact decimal share", "module": "layout", "read_only": false, "availability": {"status": "available"} },
                    { "id": VERSIONED_CAPABILITY, "version": 1, "title": "Resize a pane", "description": "The first contract", "module": "layout", "read_only": false, "availability": {"status": "available"} }
                ],
                "snapshot_scopes": [
                    { "id": "system.info", "module_id": "system", "title": "System", "description": "Build identity", "schema_version": 1, "required_permissions": ["observe"], "schema": { "type": "object" } }
                ]
            }),
        },
        (
            tools::SNAPSHOT_CAPABILITY
            | tools::DIAGNOSTICS_CAPABILITY
            | tools::CHART_WINDOW_CAPABILITY
            | tools::SCENE_CAPABILITY,
            1,
        )
        | (VERSIONED_CAPABILITY, 1 | 2) => ResponseOutcome::Success {
            result: json!({
                "echo": request.payload,
                "capability": request.capability_id,
                "version": request.capability_version,
            }),
        },
        _ => ResponseOutcome::Failure {
            error: ControlError::known(
                codes::CAPABILITY_UNKNOWN,
                "capability ID or version is not registered",
                false,
            ),
        },
    }
}

fn scratch_directory(name: &str) -> scratch::ScratchDir {
    scratch::ScratchDir::new(name)
}

#[test]
fn generic_invoke_carries_keys_and_the_wire_host_deduplicates_and_refuses_conflicts() {
    let directory = scratch_directory("keys");
    let gateway = FakeGateway::start(&directory, 0x72, 1_700_000_000_000);
    let mut server = server_over(&directory);
    let args = json!({ "capability_id": VERSIONED_CAPABILITY, "idempotency_key": "key with spaces", "payload": { "fraction": "0.4" } });
    let first = call(&mut server, 2, tools::INVOKE, args.clone());
    assert_eq!(first["isError"], false);
    assert_eq!(
        first["structuredContent"]["result"]["idempotency_key"],
        "key with spaces"
    );
    let second = call(&mut server, 3, tools::INVOKE, args.clone());
    assert_eq!(
        first["structuredContent"]["result"],
        second["structuredContent"]["result"]
    );
    assert_eq!(gateway.actions.load(Ordering::Acquire), 1);
    let mut changed = args;
    changed["payload"]["fraction"] = json!("0.5");
    let conflict = call(&mut server, 4, tools::INVOKE, changed);
    assert_eq!(
        conflict["structuredContent"]["error"]["code"],
        codes::IDEMPOTENCY_CONFLICT
    );
    let forbidden = call(
        &mut server,
        5,
        tools::INVOKE,
        json!({ "capability_id": tools::SNAPSHOT_CAPABILITY, "idempotency_key": "forbidden" }),
    );
    assert_eq!(
        forbidden["structuredContent"]["error"]["code"],
        codes::INVALID_REQUEST
    );
    assert_eq!(gateway.actions.load(Ordering::Acquire), 1);
}

#[test]
fn a_real_lost_reply_after_execution_never_invites_a_mutating_retry_even_with_a_key() {
    for keyed in [false, true] {
        let directory = scratch_directory(if keyed { "lost-key" } else { "lost-unkeyed" });
        let gateway = FakeGateway::start(&directory, 0x73, 1_700_000_000_000);
        let mut server = server_over(&directory);
        let mut args =
            json!({ "capability_id": VERSIONED_CAPABILITY, "payload": { "drop_reply": true } });
        if keyed {
            args["idempotency_key"] = json!("lost-key");
        }
        let lost = call(&mut server, 2, tools::INVOKE, args);
        assert_eq!(gateway.actions.load(Ordering::Acquire), 1);
        let error = &lost["structuredContent"]["error"];
        assert_eq!(error["code"], codes::INSTANCE_GONE);
        assert_eq!(error["retryable"], false);
        assert_eq!(error["details"]["outcome"], "unknown");
        assert!(!error["next_steps"].as_array().unwrap().is_empty());
        let readback = call(
            &mut server,
            3,
            tools::GET_SNAPSHOT,
            json!({ "scopes": ["system.info"] }),
        );
        assert_eq!(readback["structuredContent"]["result"]["actions"], 1);
        assert_eq!(gateway.actions.load(Ordering::Acquire), 1);
    }
}

#[test]
fn a_lost_read_reply_uses_the_runtime_read_only_descriptor_to_allow_retry() {
    let directory = scratch_directory("lost-read");
    let _gateway = FakeGateway::start(&directory, 0x74, 1_700_000_000_000);
    let mut server = server_over(&directory);
    let lost = call(
        &mut server,
        2,
        tools::INVOKE,
        json!({ "capability_id": tools::SNAPSHOT_CAPABILITY, "payload": { "drop_reply": true } }),
    );
    assert_eq!(lost["structuredContent"]["error"]["retryable"], true);
}

/// The fake knows no `cockpit.plugin_texts`, as an app from before it does not.
#[test]
fn an_app_from_before_a_scope_is_asked_again_without_it_and_serves() {
    let newer = BTreeSet::from([PermissionId::new("cockpit.plugin_texts").unwrap()]);
    for (known, served) in [(false, true), (true, false)] {
        let directory = scratch_directory("older-app");
        let _gateway = FakeGateway::start(&directory, 0x75, 1_700_000_000_000);
        let mut options = observer_options();
        if known {
            options.requested_scopes.extend(newer.clone());
        } else {
            options.newer_scopes = newer.clone();
        }
        let mut server = server_with(&directory, options);
        let read = json!({ "scopes": ["system.info"] });
        let read = call(&mut server, 2, tools::GET_SNAPSHOT, read);
        assert_eq!(read["isError"], !served, "asked for as known: {known}");
    }
}

fn observer_options() -> ConnectOptions {
    ConnectOptions::observer(
        "quantick-mcp test",
        "0",
        BTreeSet::from([PermissionId::new("observe").unwrap()]),
    )
}

fn server_over(directory: &Path) -> McpServer {
    server_with(directory, observer_options())
}

fn server_with(directory: &Path, options: ConnectOptions) -> McpServer {
    let link = LocalLink::new(options, Some(directory.to_path_buf()), None);
    let mut server = McpServer::new(Box::new(link), "observer");
    let reply = server
        .handle_line(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}).to_string())
        .unwrap();
    assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
    server
}

fn call(server: &mut McpServer, id: u64, name: &str, arguments: Value) -> Value {
    let reply = server
        .handle_line(
            &json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}})
                .to_string(),
        )
        .unwrap();
    assert!(
        reply.get("error").is_none(),
        "tool call {name} was a protocol error: {reply}"
    );
    reply["result"].clone()
}

#[test]
fn the_adapter_discovers_authenticates_and_reads_through_the_real_transport() {
    let directory = scratch_directory("one");
    let gateway = FakeGateway::start(&directory, 0x11, 1_700_000_000_000);
    let mut server = server_over(&directory);

    let listed = call(&mut server, 2, tools::DESCRIBE, json!({}));
    assert_eq!(listed["isError"], false);
    let instances = listed["structuredContent"]["instances"].as_array().unwrap();
    assert_eq!(instances.len(), 1);
    assert_eq!(instances[0]["instance_id"], gateway.instance_id.to_string());
    assert_eq!(instances[0]["application_version"], "0.1.0-fake");

    let described = call(
        &mut server,
        3,
        tools::DESCRIBE,
        json!({ "instance_id": gateway.instance_id.to_string() }),
    );
    assert_eq!(described["isError"], false);
    assert_eq!(
        described["structuredContent"]["result"]["capabilities"][0]["id"],
        tools::DESCRIBE_CAPABILITY
    );
    assert_eq!(
        described["structuredContent"]["instance_id"],
        gateway.instance_id.to_string()
    );
    assert!(
        described["structuredContent"]["result"]["capabilities"][0]
            .get("description")
            .is_none(),
        "quantick_describe is an index; the lookup carries the prose"
    );
    // Wire compatibility: the registry document itself is still one invoke
    // away, unchanged.
    let document = call(
        &mut server,
        8,
        tools::INVOKE,
        json!({ "capability_id": tools::DESCRIBE_CAPABILITY }),
    );
    assert_eq!(document["isError"], false, "{document}");
    assert_eq!(
        document["structuredContent"]["result"]["capabilities"][0]["description"],
        "Report the instance"
    );
    assert_eq!(
        document["structuredContent"]["result"]["snapshot_scopes"][0]["schema"],
        json!({ "type": "object" })
    );

    // One live instance: no routing id needed, and the routing id never
    // reaches the gateway's payload.
    let snapshot = call(
        &mut server,
        4,
        tools::GET_SNAPSHOT,
        json!({ "scopes": ["system.info"] }),
    );
    assert_eq!(snapshot["isError"], false);
    assert_eq!(
        snapshot["structuredContent"]["result"]["echo"],
        json!({ "scopes": ["system.info"] })
    );
    assert_eq!(snapshot["structuredContent"]["capture_revision"], "1");

    let searched = call(
        &mut server,
        5,
        tools::SEARCH_CAPABILITIES,
        json!({ "query": "snapshot" }),
    );
    assert_eq!(searched["structuredContent"]["capability_count"], 1);
    assert_eq!(
        searched["structuredContent"]["capabilities"][0]["id"],
        tools::SNAPSHOT_CAPABILITY
    );

    let refused = call(
        &mut server,
        6,
        tools::INVOKE,
        json!({ "capability_id": "paper.order.place", "payload": {} }),
    );
    assert_eq!(refused["isError"], true);
    assert_eq!(
        refused["structuredContent"]["error"]["code"],
        "control.capability_unknown"
    );

    let elsewhere = call(
        &mut server,
        7,
        tools::GET_DIAGNOSTICS,
        json!({ "instance_id": InstanceId::from_bytes([0x99; 16]).to_string() }),
    );
    assert_eq!(elsewhere["isError"], true);
    assert_eq!(
        elsewhere["structuredContent"]["error"]["code"],
        "control.instance_gone"
    );

    drop(gateway);
    let _ = std::fs::remove_dir_all(&directory);
}

/// D20 through the real transport: an omitted version is the newest the
/// instance registers for that ID, an explicit one is honoured, and a
/// capability that only ever had version 1 still answers without one.
#[test]
fn an_omitted_version_reaches_the_newest_registered_one_and_an_explicit_one_is_kept() {
    let directory = scratch_directory("versions");
    let gateway = FakeGateway::start(&directory, 0x77, 1_700_000_000_000);
    let mut server = server_over(&directory);

    let newest = call(
        &mut server,
        2,
        tools::INVOKE,
        json!({ "capability_id": VERSIONED_CAPABILITY, "payload": { "fraction": "0.4" } }),
    );
    assert_eq!(newest["isError"], false, "{newest}");
    assert_eq!(
        newest["structuredContent"]["result"]["version"], 2,
        "the gateway was asked for version 2, the newest it registers"
    );
    assert_eq!(
        newest["structuredContent"]["capability_version"], 2,
        "and the result says which version answered"
    );
    assert_eq!(
        newest["structuredContent"]["result"]["echo"],
        json!({ "fraction": "0.4" }),
        "the payload reaches the resolved version untouched"
    );

    let first = call(
        &mut server,
        3,
        tools::INVOKE,
        json!({ "capability_id": VERSIONED_CAPABILITY, "capability_version": 1, "payload": {} }),
    );
    assert_eq!(first["isError"], false, "{first}");
    assert_eq!(
        first["structuredContent"]["result"]["version"], 1,
        "an explicit version passes through unchanged"
    );
    assert_eq!(first["structuredContent"]["capability_version"], 1);

    let only = call(
        &mut server,
        4,
        tools::INVOKE,
        json!({ "capability_id": tools::SNAPSHOT_CAPABILITY, "payload": { "scopes": ["system.info"] } }),
    );
    assert_eq!(only["isError"], false, "{only}");
    assert_eq!(
        only["structuredContent"]["result"]["version"], 1,
        "a capability registered only at version 1 still answers without one"
    );

    let unregistered = call(
        &mut server,
        5,
        tools::INVOKE,
        json!({ "capability_id": VERSIONED_CAPABILITY, "capability_version": 3, "payload": {} }),
    );
    assert_eq!(unregistered["isError"], true);
    assert_eq!(
        unregistered["structuredContent"]["error"]["code"], "control.capability_unknown",
        "an explicit version the instance lacks is refused, not rounded down"
    );

    drop(gateway);
}

#[test]
fn two_live_instances_are_listed_in_order_and_never_chosen_silently() {
    let directory = scratch_directory("two");
    let later = FakeGateway::start(&directory, 0x22, 1_700_000_000_500);
    let earlier = FakeGateway::start(&directory, 0x33, 1_700_000_000_100);
    let mut server = server_over(&directory);

    let listed = call(&mut server, 2, tools::DESCRIBE, json!({}));
    let instances = listed["structuredContent"]["instances"].as_array().unwrap();
    assert_eq!(instances.len(), 2);
    assert_eq!(
        instances[0]["instance_id"],
        earlier.instance_id.to_string(),
        "published_at_unix_ms orders the list, not the file system"
    );
    assert_eq!(instances[1]["instance_id"], later.instance_id.to_string());

    let ambiguous = call(&mut server, 3, tools::GET_DIAGNOSTICS, json!({}));
    assert_eq!(ambiguous["isError"], true);
    assert_eq!(
        ambiguous["structuredContent"]["error"]["code"],
        "control.instance_ambiguous"
    );
    assert_eq!(
        ambiguous["structuredContent"]["error"]["details"]["instance_ids"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let chosen = call(
        &mut server,
        4,
        tools::GET_DIAGNOSTICS,
        json!({ "instance_id": later.instance_id.to_string() }),
    );
    assert_eq!(chosen["isError"], false);
    assert_eq!(
        chosen["structuredContent"]["instance_id"],
        later.instance_id.to_string()
    );

    drop(later);
    drop(earlier);
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_pinned_adapter_lists_only_its_instance_and_fails_when_it_is_gone() {
    let directory = scratch_directory("pinned-listing");
    let first = FakeGateway::start(&directory, 0x44, 1_700_000_000_000);
    let options = ConnectOptions::observer(
        "quantick-mcp test",
        "0",
        BTreeSet::from([PermissionId::new("observe").unwrap()]),
    );
    let link = LocalLink::new(
        options,
        Some(directory.path().to_path_buf()),
        Some(first.instance_id.clone()),
    );
    let mut server = McpServer::new(Box::new(link), "observer");
    server
        .handle_line(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}).to_string())
        .unwrap();
    // A second instance appears: the pinned listing still names one.
    let second = FakeGateway::start(&directory, 0x66, 1_700_000_000_001);
    let listed = call(&mut server, 2, tools::DESCRIBE, json!({}));
    assert_eq!(listed["isError"], false);
    let instances = listed["structuredContent"]["instances"]
        .as_array()
        .expect("a listing");
    assert_eq!(instances.len(), 1);
    assert_eq!(
        instances[0]["instance_id"],
        first.instance_id.to_string(),
        "the pin applies to the listing too"
    );
    // The pinned instance goes away: the listing fails like every other call.
    drop(first);
    let gone = call(&mut server, 3, tools::DESCRIBE, json!({}));
    assert_eq!(gone["isError"], true);
    assert_eq!(
        gone["structuredContent"]["error"]["code"],
        "control.instance_gone"
    );
    drop(second);
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_pinned_adapter_refuses_a_contradicting_routing_id() {
    let directory = scratch_directory("pinned");
    let gateway = FakeGateway::start(&directory, 0x44, 1_700_000_000_000);
    let options = ConnectOptions::observer(
        "quantick-mcp test",
        "0",
        BTreeSet::from([PermissionId::new("observe").unwrap()]),
    );
    let link = LocalLink::new(
        options,
        Some(directory.path().to_path_buf()),
        Some(gateway.instance_id.clone()),
    );
    let mut server = McpServer::new(Box::new(link), "observer");
    server
        .handle_line(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}).to_string())
        .unwrap();
    let pinned = call(&mut server, 2, tools::GET_DIAGNOSTICS, json!({}));
    assert_eq!(pinned["isError"], false);
    let other = call(
        &mut server,
        3,
        tools::GET_DIAGNOSTICS,
        json!({ "instance_id": InstanceId::from_bytes([0x55; 16]).to_string() }),
    );
    assert_eq!(other["isError"], true);
    assert_eq!(
        other["structuredContent"]["error"]["code"],
        "control.invalid_request"
    );
    drop(gateway);
    let _ = std::fs::remove_dir_all(&directory);
}
