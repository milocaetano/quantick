use quantick_control::id::InstanceId;

use super::*;
use crate::fake::FakeLink;

#[test]
fn independent_sensitive_opt_ins_advertise_loss_without_claiming_other_consent() {
    for profile in [OBSERVER_PROFILE, COCKPIT_PROFILE] {
        for deletion in [false, true] {
            for indicators in [false, true] {
                let mut server = McpServer::new_with_opt_ins(
                    Box::new(FakeLink::default()),
                    profile,
                    false,
                    deletion,
                    indicators,
                );
                let reply = server
                    .handle_line(&request(1, "initialize", json!({})))
                    .unwrap();
                let instructions = reply["result"]["instructions"].as_str().unwrap();
                assert_eq!(
                    instructions.contains("Native indicator edits are requested"),
                    profile == COCKPIT_PROFILE && indicators
                );
                let reply = server
                    .handle_line(&request(2, "tools/list", json!({})))
                    .unwrap();
                let invoke = reply["result"]["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|tool| tool["name"] == tools::INVOKE);
                if profile == COCKPIT_PROFILE {
                    assert_eq!(
                        invoke.unwrap()["annotations"]["destructiveHint"],
                        deletion || indicators
                    );
                } else if let Some(invoke) = invoke {
                    assert_eq!(invoke["annotations"]["destructiveHint"], false);
                }
            }
        }
    }
}

fn server_over(link: FakeLink) -> McpServer {
    McpServer::new(Box::new(link), "observer")
}

fn request(id: u64, method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

fn initialized(mut server: McpServer) -> McpServer {
    let reply = server
        .handle_line(&request(1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}})))
        .unwrap();
    assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
    assert!(
        server
            .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none()
    );
    assert!(server.is_initialized());
    server
}

#[test]
fn the_instructions_lead_with_the_four_rules() {
    let observer = instructions("observer");
    let lead: String = observer.chars().take(INSTRUCTIONS_LEAD_CHARS).collect();
    for rule in [
        "ALREADY running",
        "never starts Quantick",
        "quantick_describe first",
        "instance_id",
        "nothing is chosen silently",
        "read-only",
    ] {
        assert!(
            lead.contains(rule),
            "the first 512 characters must state: {rule}"
        );
    }
}

/// The guardrail the client surfaces has to describe the tools it is
/// surfaced beside: an annotator connection is told it can write, and
/// told exactly how far that goes.
#[test]
fn the_instructions_state_the_authority_the_connection_actually_holds() {
    let annotator = instructions("annotator");
    assert!(
        !annotator.contains("read-only"),
        "a connection that lists five write tools is not read-only: {annotator}"
    );
    for promise in [
        "annotator profile",
        "visibly attributed",
        "removable in one action",
        "nothing can delete the trader's own work",
    ] {
        assert!(
            annotator.contains(promise),
            "the annotator instructions must state: {promise}"
        );
    }
    assert!(instructions("observer").contains("read-only"));
    let cockpit = instructions("cockpit");
    for condition in [
        "--allow-recovery",
        "cockpit.recover",
        "close paper positions",
        "disarm strategies",
        "effective scopes",
    ] {
        assert!(
            cockpit.contains(condition),
            "cockpit authority states {condition}"
        );
    }
}

#[test]
fn initialize_negotiates_and_requests_before_it_are_refused() {
    let mut server = server_over(FakeLink::default());
    let refused = server
        .handle_line(&request(5, "tools/list", json!({})))
        .unwrap();
    assert_eq!(refused["error"]["code"], INVALID_REQUEST);
    // A ping is allowed at any time.
    assert_eq!(
        server.handle_line(&request(6, "ping", json!({}))).unwrap()["result"],
        json!({})
    );
    let reply = server
        .handle_line(&request(
            1,
            "initialize",
            json!({"protocolVersion": "2099-01-01"}),
        ))
        .unwrap();
    assert_eq!(reply["result"]["protocolVersion"], LATEST_PROTOCOL_VERSION);
    assert_eq!(reply["result"]["serverInfo"]["name"], SERVER_NAME);
    assert_eq!(
        reply["result"]["capabilities"]["tools"]["listChanged"],
        false
    );
    assert!(
        reply["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("never starts Quantick")
    );
}

#[test]
fn tools_list_is_the_fixed_set_and_unknown_methods_are_not_found() {
    let mut server = initialized(server_over(FakeLink::default()));
    let reply = server
        .handle_line(&request(2, "tools/list", json!({})))
        .unwrap();
    let names = reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(names.len(), 9);
    assert_eq!(names[0], tools::DESCRIBE);
    assert!(names.contains(&tools::WAIT_FOR_CHANGE.to_owned()));
    assert!(names.contains(&tools::GET_SCENE.to_owned()));
    // The two evidence tools belong to the analyst ceiling: this server
    // is the read-only floor, and both need a scope it does not hold.
    assert!(!names.contains(&tools::CAPTURE_EVIDENCE.to_owned()));
    assert!(!names.contains(&tools::CAPTURE_CHART.to_owned()));
    let missing = server
        .handle_line(&request(3, "resources/list", json!({})))
        .unwrap();
    assert_eq!(missing["error"]["code"], METHOD_NOT_FOUND);
}

/// Normalizing an unrecognised ceiling to the read-only floor is right;
/// doing it to a ceiling the adapter accepts takes tools away from a
/// grant that reaches them. `cockpit` fell through that way and was
/// served nine observer tools: no evidence capture, no chart capture and
/// no annotate tier, against a grant that held all three.
#[test]
fn every_accepted_ceiling_keeps_the_tools_its_grant_reaches() {
    for ceiling in [
        tools::ANALYST_PROFILE,
        tools::ANNOTATOR_PROFILE,
        tools::COCKPIT_PROFILE,
    ] {
        let mut server = initialized(McpServer::new(Box::new(FakeLink::default()), ceiling));
        let reply = server
            .handle_line(&request(2, "tools/list", json!({})))
            .unwrap();
        let names = reply["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        for tool in [tools::CAPTURE_EVIDENCE, tools::CAPTURE_CHART] {
            assert!(
                names.contains(&tool.to_owned()),
                "`{ceiling}` reaches {tool} and must be offered it"
            );
        }
        let writes = names.contains(&tools::ANNOTATE.to_owned());
        assert_eq!(
            writes,
            ceiling != tools::ANALYST_PROFILE,
            "`{ceiling}` is offered the annotate tier only if it writes"
        );
        // The tool list and the instructions are built from the same
        // normalized ceiling, and they have to *say* the same thing: a
        // client told "read-only" while holding `quantick_annotate` has
        // a guardrail pointing the wrong way.
        let told_read_only = instructions(ceiling).contains("is read-only");
        assert_eq!(
            told_read_only, !writes,
            "`{ceiling}` is told it is read-only only if it is"
        );
    }
}

#[test]
fn describe_lists_instances_and_forwards_to_one_when_named() {
    let id = InstanceId::from_bytes([9; 16]);
    let mut link = FakeLink::default();
    link.add_instance(id.clone());
    let mut server = initialized(server_over(link));
    let listed = server
        .handle_line(&request(2, "tools/call", json!({"name": tools::DESCRIBE})))
        .unwrap();
    let result = &listed["result"];
    assert_eq!(result["isError"], false);
    assert_eq!(
        result["structuredContent"]["instances"][0]["instance_id"],
        id.to_string()
    );
    let described = server
        .handle_line(&request(
            3,
            "tools/call",
            json!({"name": tools::DESCRIBE, "arguments": {"instance_id": id.to_string()}}),
        ))
        .unwrap();
    assert_eq!(described["result"]["isError"], false);
    assert_eq!(
        described["result"]["structuredContent"]["result"]["capabilities"][0]["id"],
        tools::DESCRIBE_CAPABILITY
    );
    let content = described["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        content.contains(tools::DESCRIBE_CAPABILITY),
        "the text block repeats the JSON"
    );
}

#[test]
fn the_routing_id_never_reaches_the_instance_and_an_unknown_tool_is_a_protocol_error() {
    let id = InstanceId::from_bytes([9; 16]);
    let mut link = FakeLink::default();
    link.add_instance(id.clone());
    let mut server = initialized(server_over(link));
    let reply = server
        .handle_line(&request(
            2,
            "tools/call",
            json!({"name": tools::GET_SNAPSHOT, "arguments": {"instance_id": id.to_string(), "scopes": ["system.info"]}}),
        ))
        .unwrap();
    assert_eq!(reply["result"]["isError"], false);
    assert_eq!(
        reply["result"]["structuredContent"]["result"]["echo"]["scopes"][0],
        "system.info"
    );
    assert!(
        reply["result"]["structuredContent"]["result"]["echo"]
            .get("instance_id")
            .is_none(),
        "the routing id is stripped before the payload is forwarded"
    );
    let unknown = server
        .handle_line(&request(
            3,
            "tools/call",
            json!({"name": "quantick_delete_everything"}),
        ))
        .unwrap();
    assert_eq!(unknown["error"]["code"], INVALID_PARAMS);
}

/// Every named read the adapter lists must actually reach its capability.
///
/// `quantick_get_scene` was listed and routed while the port's own
/// registered-read set had never heard of `scene.read`, so the call came
/// back `control.permission_denied` — a refusal that was not true of any
/// real instance. Nothing caught it because no test called a scene, only
/// looked for its name in the list. This one calls every read there is.
#[test]
fn every_listed_read_reaches_its_capability_instead_of_being_refused() {
    let id = InstanceId::from_bytes([7; 16]);
    for name in [
        tools::GET_SNAPSHOT,
        tools::GET_CHART_WINDOW,
        tools::GET_DIAGNOSTICS,
        tools::GET_SCENE,
        tools::CAPTURE_EVIDENCE,
        tools::READ_EVENTS,
        tools::WAIT_FOR_CHANGE,
    ] {
        let mut link = FakeLink::default();
        link.add_instance(id.clone());
        let mut server = initialized(server_over(link));
        let reply = server
            .handle_line(&request(2, "tools/call", json!({"name": name})))
            .unwrap();
        assert_eq!(
            reply["result"]["isError"], false,
            "{name} was refused: {:?}",
            reply["result"]["structuredContent"]
        );
    }
}

#[test]
fn routing_failures_and_refused_writes_are_tool_errors_with_their_codes() {
    let mut server = initialized(server_over(FakeLink::default()));
    let none = server
        .handle_line(&request(
            2,
            "tools/call",
            json!({"name": tools::GET_DIAGNOSTICS}),
        ))
        .unwrap();
    assert_eq!(none["result"]["isError"], true);
    assert_eq!(
        none["result"]["structuredContent"]["error"]["code"],
        "control.instance_gone"
    );

    let mut link = FakeLink::default();
    link.add_instance(InstanceId::from_bytes([1; 16]));
    link.add_instance(InstanceId::from_bytes([2; 16]));
    let mut server = initialized(server_over(link));
    let many = server
        .handle_line(&request(
            3,
            "tools/call",
            json!({"name": tools::GET_DIAGNOSTICS}),
        ))
        .unwrap();
    assert_eq!(
        many["result"]["structuredContent"]["error"]["code"],
        "control.instance_ambiguous"
    );
    assert_eq!(
        many["result"]["structuredContent"]["error"]["details"]["instance_ids"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let write = server
        .handle_line(&request(
            4,
            "tools/call",
            json!({"name": tools::INVOKE, "arguments": {"instance_id": InstanceId::from_bytes([1; 16]).to_string(), "capability_id": "paper.order.place", "payload": {}}}),
        ))
        .unwrap();
    assert_eq!(write["result"]["isError"], true);
    assert_eq!(
        write["result"]["structuredContent"]["error"]["code"],
        "control.permission_denied"
    );
}

#[test]
fn search_filters_the_described_registry() {
    let id = InstanceId::from_bytes([9; 16]);
    let mut link = FakeLink::default();
    link.add_instance(id);
    let mut server = initialized(server_over(link));
    let reply = server
        .handle_line(&request(
            2,
            "tools/call",
            json!({"name": tools::SEARCH_CAPABILITIES, "arguments": {"query": "chart"}}),
        ))
        .unwrap();
    let found = &reply["result"]["structuredContent"];
    assert_eq!(found["capability_count"], 1);
    assert_eq!(
        found["capabilities"][0]["id"],
        tools::CHART_WINDOW_CAPABILITY
    );
    assert_eq!(found["snapshot_scopes"][0]["id"], "chart.summary");
    assert!(
        found["snapshot_scopes"][0].get("schema").is_none(),
        "the search names a scope; control.describe carries its schema"
    );
    // A scope is found by its own ID — the field the contract's describe
    // document actually carries.
    let by_id = server
        .handle_line(&request(
            4,
            "tools/call",
            json!({"name": tools::SEARCH_CAPABILITIES, "arguments": {"query": "system.info"}}),
        ))
        .unwrap();
    assert_eq!(
        by_id["result"]["structuredContent"]["snapshot_scope_count"],
        1
    );
    assert_eq!(
        by_id["result"]["structuredContent"]["snapshot_scopes"][0]["id"],
        "system.info"
    );
    let all = server
        .handle_line(&request(
            3,
            "tools/call",
            json!({"name": tools::SEARCH_CAPABILITIES}),
        ))
        .unwrap();
    assert_eq!(all["result"]["structuredContent"]["capability_count"], 2);
}

#[test]
fn a_frame_with_an_id_but_no_method_result_or_error_is_answered_not_dropped() {
    let mut server = initialized(server_over(FakeLink::default()));
    let reply = server
        .handle_line(r#"{"jsonrpc":"2.0","id":7,"params":{}}"#)
        .expect("a malformed request with an id is answered");
    assert_eq!(reply["id"], 7);
    assert_eq!(reply["error"]["code"], jsonrpc::INVALID_REQUEST);
    let reply = server
        .handle_line(r#"{"jsonrpc":"2.0","id":"m","method":5}"#)
        .expect("a non-string method with an id is answered");
    assert_eq!(reply["id"], "m");
    assert_eq!(reply["error"]["code"], jsonrpc::INVALID_REQUEST);
    // A real response to nothing this server sent is still dropped.
    assert!(
        server
            .handle_line(r#"{"jsonrpc":"2.0","id":"x","result":{}}"#)
            .is_none()
    );
}

#[test]
fn an_overlong_or_non_utf8_line_is_answered_not_fatal() {
    let mut server = server_over(FakeLink::default());
    let mut input = Vec::new();
    input.extend_from_slice(
        request(1, "initialize", json!({"protocolVersion": "2025-06-18"})).as_bytes(),
    );
    input.push(b'\n');
    // A line longer than the request limit, then a valid ping, then a
    // line with a stray non-UTF-8 byte, then another ping.
    input.extend(std::iter::repeat_n(b'x', MCP_FRAME_MAX_BYTES + 10));
    input.push(b'\n');
    input.extend_from_slice(request(2, "ping", json!({})).as_bytes());
    input.push(b'\n');
    input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\",\"x\":\"\xff\"}\n");
    input.extend_from_slice(request(4, "ping", json!({})).as_bytes());
    input.push(b'\n');
    let mut output = Vec::new();
    server.serve(input.as_slice(), &mut output).unwrap();
    let frames = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        frames.len(),
        5,
        "initialize, too-long error, ping, utf-8 error, ping"
    );
    assert_eq!(frames[1]["error"]["code"], jsonrpc::PARSE_ERROR);
    assert!(frames[1]["id"].is_null());
    assert_eq!(frames[2]["id"], 2);
    assert_eq!(frames[3]["error"]["code"], jsonrpc::PARSE_ERROR);
    assert_eq!(frames[4]["id"], 4);
}

#[test]
fn the_serve_loop_writes_only_frames_and_answers_garbage_with_a_null_id() {
    let mut server = server_over(FakeLink::default());
    let input = [
        request(1, "initialize", json!({"protocolVersion": "2025-06-18"})),
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.to_owned(),
        "this is not json".to_owned(),
        String::new(),
        request(2, "ping", json!({})),
    ]
    .join("\n");
    let mut output = Vec::new();
    server.serve(input.as_bytes(), &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    let lines = text.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 3, "one frame per answered line, nothing else");
    for line in &lines {
        let frame: Value = serde_json::from_str(line).expect("every line is JSON");
        assert_eq!(frame["jsonrpc"], "2.0");
    }
    let garbage: Value = serde_json::from_str(lines[1]).unwrap();
    assert!(garbage["id"].is_null());
    assert_eq!(garbage["error"]["code"], jsonrpc::PARSE_ERROR);
}

/// The tool list is repeated into a model's context on every request a
/// client makes, so the frame carries what a caller needs and not the
/// schema of what it will get back and can already see.
#[test]
fn the_published_tool_list_leaves_its_output_schemas_behind() {
    let published = published_tools(tools::tools(COCKPIT_PROFILE), false);
    assert!(!published.is_empty(), "the cockpit ceiling offers tools");
    for tool in &published {
        assert!(
            tool.output_schema.is_none(),
            "{} publishes no output schema",
            tool.name
        );
        assert!(
            !tool.description.is_empty(),
            "{} still says what it does",
            tool.name
        );
        assert!(
            tool.input_schema["properties"].is_object(),
            "{} still says what it takes",
            tool.name
        );
    }
}

/// A client that validates against the schemas asks for them, and gets
/// exactly what `tools::tools` owns - not a trimmed copy of it.
#[test]
fn a_client_that_asks_for_output_schemas_gets_them_unchanged() {
    let owned = tools::tools(COCKPIT_PROFILE);
    let published = published_tools(owned.clone(), true);
    assert_eq!(published, owned);
    assert!(
        published.iter().any(|tool| tool.output_schema.is_some()),
        "the ceiling has schemas to publish in the first place"
    );
}

/// The reason the schemas left: a ceiling on the frame every client pays
/// for. Raising it is a deliberate act, not a schema quietly growing.
#[test]
fn the_cockpit_tool_list_frame_stays_under_its_ceiling() {
    let owned = tools::tools(COCKPIT_PROFILE);
    let with_schemas = serde_json::to_string(&json!({ "tools": owned.clone() }))
        .unwrap()
        .len();
    let frame = json!({ "tools": published_tools(owned, false) });
    let bytes = serde_json::to_string(&frame).unwrap().len();
    println!("cockpit tools/list: {with_schemas} bytes with schemas, {bytes} without");
    assert!(
        bytes <= 26_000,
        "the cockpit tools/list frame is {bytes} bytes, over its 26,000 ceiling"
    );
}
