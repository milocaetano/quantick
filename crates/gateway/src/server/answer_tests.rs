//! An answer the wire refuses still reaches its client, as a refusal.

use std::io::Read as _;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use quantick_control::codec::BoundedCodec;
use quantick_control::envelope::{ResponseEnvelope, ResponseOutcome};
use quantick_control::error::codes;
use quantick_control::handshake::CURRENT_PROTOCOL_VERSION;
use quantick_control::id::{InstanceId, RequestId};
use quantick_control::limits::CONTROL_RUNTIME_ID_BYTES;
use serde_json::json;

use super::write_answer;

/// A v1 layout call acts and answers a float `fraction` the codec refuses to
/// write. The client still gets a frame: `refusal::unencodable`'s refusal,
/// addressed to the request that asked, so a keyed retry the store replays
/// meets the same refusal. What the refusal says is `control-host`'s test.
#[test]
fn an_answer_the_wire_refuses_reaches_the_client_as_a_may_have_acted_refusal() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (server, _) = listener.accept().unwrap();
    let codec = BoundedCodec::default();
    let response = ResponseEnvelope {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        request_id: RequestId::new("collapse-1").unwrap(),
        instance_id: InstanceId::from_bytes([3; CONTROL_RUNTIME_ID_BYTES]),
        capture_revision: None,
        module_revisions: Vec::new(),
        outcome: ResponseOutcome::Success {
            result: json!({ "collapsed": true, "fraction": 0.4 }),
        },
        warnings: Vec::new(),
    };
    let mut released = false;
    write_answer(
        &Arc::new(Mutex::new(server)),
        &codec,
        response,
        || released = true,
        || {},
    );
    assert!(released, "the request's ID is released all the same");

    let mut frame = Vec::new();
    client.read_to_end(&mut frame).unwrap();
    let answer = codec.decode_response_frame(&frame).unwrap();
    assert_eq!(answer.request_id.as_str(), "collapse-1");
    let ResponseOutcome::Failure { error } = answer.outcome else {
        panic!(
            "a refusal, not the unencodable answer: {:?}",
            answer.outcome
        );
    };
    assert_eq!(error.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
    assert!(
        !error.context.next_steps.is_empty(),
        "it says what to do next"
    );
}
