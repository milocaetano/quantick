use std::{io::Read as _, net::TcpListener, sync::mpsc, thread};

use quantick_control::{
    handshake::{
        BearerToken, CURRENT_PROTOCOL_VERSION, HandshakeReply, ProtocolLimits, ProtocolVersionRange,
    },
    id::{ConnectionId, ProcessNonce},
};

use super::*;

fn options() -> ConnectOptions {
    ConnectOptions::observer(
        "client under test",
        "0.0.0",
        BTreeSet::from([PermissionId::new("observe").unwrap()]),
    )
}

fn descriptor_for(port: u16) -> InstanceDescriptor {
    InstanceDescriptor {
        descriptor_version: quantick_control::descriptor::INSTANCE_DESCRIPTOR_VERSION,
        instance_id: InstanceId::from_bytes([1; 16]),
        process_nonce: ProcessNonce::from_bytes([2; 16]),
        process_id: 4242,
        process_started_at_unix_ms: 1_700_000_000_000,
        application_version: "0.1.0".to_owned(),
        application_commit: "abc123".to_owned(),
        protocol_versions: ProtocolVersionRange::new(
            CURRENT_PROTOCOL_VERSION,
            CURRENT_PROTOCOL_VERSION,
        )
        .unwrap(),
        transport: quantick_control::descriptor::INSTANCE_DESCRIPTOR_TRANSPORT.to_owned(),
        host: quantick_control::descriptor::INSTANCE_DESCRIPTOR_HOST.to_owned(),
        port,
        bearer_token: BearerToken::from_bytes([7; 32]),
        published_at_unix_ms: 1_700_000_000_500,
    }
}

/// A second implementation of the server side of the handshake: a loopback
/// listener that accepts one connection, reads the handshake frame, and
/// answers with the reply the test chose. It proves the client speaks the
/// contract's framing against something that is not the application.
fn fake_gateway(reply: HandshakeReply) -> (u16, mpsc::Receiver<HandshakeRequest>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (seen_tx, seen_rx) = mpsc::channel();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let codec = BoundedCodec::handshake();
        let request = codec.read_handshake_request(&mut stream).unwrap();
        let frame = codec.encode(FrameRole::Response, &reply).unwrap();
        // Observe the request before the reply lets the caller drop its receiver.
        seen_tx.send(request).unwrap();
        stream.write_all(&frame).unwrap();
        // Hold the socket open until the client is done with it.
        let mut sink = [0u8; 1];
        let _ = stream.read(&mut sink);
    });
    (port, seen_rx)
}

fn accepted_reply(request_nonce: &ProcessNonce) -> HandshakeReply {
    HandshakeReply::Accepted(HandshakeResponse {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        instance_id: InstanceId::from_bytes([1; 16]),
        process_nonce: request_nonce.clone(),
        connection_id: ConnectionId::from_bytes([3; 16]),
        application_version: "0.1.0".to_owned(),
        application_commit: "abc123".to_owned(),
        effective_profile: ProfileId::new("observer").unwrap(),
        effective_scopes: BTreeSet::from([PermissionId::new("observe").unwrap()]),
        effective_limits: ProtocolLimits::default(),
    })
}

#[test]
fn the_client_sends_the_descriptor_token_and_keeps_the_accepted_handshake() {
    let (port, seen) = fake_gateway(accepted_reply(&ProcessNonce::from_bytes([2; 16])));
    let client = LocalClient::connect(descriptor_for(port), &options()).unwrap();
    let request = seen.recv().unwrap();
    assert_eq!(request.bearer_token, BearerToken::from_bytes([7; 32]));
    assert_eq!(request.client_name, "client under test");
    assert_eq!(request.requested_profile.as_str(), "observer");
    assert_eq!(
        client.effective_scopes(),
        &BTreeSet::from([PermissionId::new("observe").unwrap()])
    );
    assert_eq!(
        client.handshake().protocol_version,
        CURRENT_PROTOCOL_VERSION
    );
}

#[test]
fn a_rejected_handshake_surfaces_the_gateway_error_code() {
    let (port, _seen) = fake_gateway(HandshakeReply::Rejected {
        error: ControlError::known(codes::AUTH_FAILED, "no", false),
    });
    let error = LocalClient::connect(descriptor_for(port), &options()).unwrap_err();
    assert_eq!(error.code.as_str(), codes::AUTH_FAILED);
}

#[test]
fn a_reply_for_another_process_is_refused_before_any_request() {
    // The descriptor promised nonce [2; 16]; the gateway answers as [9; 16].
    let (port, _seen) = fake_gateway(accepted_reply(&ProcessNonce::from_bytes([9; 16])));
    assert!(LocalClient::connect(descriptor_for(port), &options()).is_err());
}

#[test]
fn a_closed_port_is_instance_gone_with_a_next_step() {
    // Bound for the whole test and never listening: nobody answers on the
    // port, and nobody else is given it.
    let closed = tokio::net::TcpSocket::new_v4().unwrap();
    closed.bind((Ipv4Addr::LOCALHOST, 0).into()).unwrap();
    let port = closed.local_addr().unwrap().port();
    let error = LocalClient::connect(descriptor_for(port), &options()).unwrap_err();
    assert_eq!(error.code.as_str(), codes::INSTANCE_GONE);
    assert!(error.retryable);
    assert!(!error.context.next_steps.is_empty());
}

#[test]
fn a_named_instance_is_selected_among_many() {
    // Both ends of the list, so neither `first()` nor `last()` passes.
    for wanted in [
        InstanceId::from_bytes([1; 16]),
        InstanceId::from_bytes([5; 16]),
    ] {
        let nonce = ProcessNonce::from_bytes([2; 16]);
        let (first_port, _a) = fake_gateway(accepted_reply(&nonce));
        let (second_port, _b) = fake_gateway(accepted_reply(&nonce));
        let first = LocalClient::connect(descriptor_for(first_port), &options()).unwrap();
        let mut second = LocalClient::connect(descriptor_for(second_port), &options()).unwrap();
        // Relabelled after the handshake, as below: selection is under test.
        second.descriptor.instance_id = InstanceId::from_bytes([5; 16]);
        let many = LiveInstances {
            clients: vec![first, second],
            issues: Vec::new(),
            next_steps: Vec::new(),
        };
        let selected = many.select(Some(&wanted)).unwrap();
        assert_eq!(selected.descriptor().instance_id, wanted);
    }
}

#[test]
fn selection_never_picks_silently_among_many_and_says_so_when_there_are_none() {
    let none = LiveInstances {
        clients: Vec::new(),
        issues: Vec::new(),
        next_steps: vec!["start it".to_owned()],
    };
    let error = none.select(None).unwrap_err();
    assert_eq!(error.code.as_str(), codes::INSTANCE_GONE);
    assert_eq!(error.context.next_steps, vec!["start it".to_owned()]);

    let (first_port, _a) = fake_gateway(accepted_reply(&ProcessNonce::from_bytes([2; 16])));
    let (second_port, _b) = fake_gateway(accepted_reply(&ProcessNonce::from_bytes([2; 16])));
    let first = LocalClient::connect(descriptor_for(first_port), &options()).unwrap();
    let mut second_descriptor = descriptor_for(second_port);
    second_descriptor.instance_id = InstanceId::from_bytes([5; 16]);
    second_descriptor.published_at_unix_ms += 1;
    let mut second_options = options();
    second_options.client_name = "second".to_owned();
    // The fake gateway answers for instance [1; 16]; skip the identity
    // check here by connecting with a matching descriptor and relabelling
    // afterwards — selection is what is under test, not the handshake.
    let mut second = LocalClient::connect(descriptor_for(second_port), &second_options).unwrap();
    second.descriptor = second_descriptor;
    let many = LiveInstances {
        clients: vec![first, second],
        issues: Vec::new(),
        next_steps: Vec::new(),
    };
    assert_eq!(many.instance_ids().len(), 2);
    let error = many.select(None).unwrap_err();
    assert_eq!(error.code.as_str(), codes::INSTANCE_AMBIGUOUS);
    assert_eq!(
        error.context.details.unwrap()["instance_ids"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn an_empty_directory_discovers_nothing_and_creates_nothing() {
    // A directory that does not exist, inside one that does: discovery
    // refuses a descriptor directory whose ACL is not already private,
    // and a folder `ScratchDir` created carries the default one. The
    // scratch value is still what removes whatever discovery leaves.
    let scratch = crate::scratch::ScratchDir::new("empty");
    let directory = scratch.join("instances");
    let live = discover_in(&directory, &options()).unwrap();
    assert!(live.clients.is_empty());
    assert!(!live.next_steps.is_empty());
    assert!(
        !directory.exists(),
        "discovery must not create the directory"
    );
}
