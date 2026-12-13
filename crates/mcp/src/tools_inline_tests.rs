use quantick_control::{error::ControlError, schema::validate_schema};

use super::discovery::{
    CAPABILITY_ID_KEY, CAPABILITY_VERSION_KEY, DESCRIBED_CAPABILITIES_KEY,
    newest_registered_version,
};
use super::schema::{invoke_schema, parse_schema};
use super::*;

#[test]
fn every_tool_schema_is_a_valid_draft_2020_12_document_with_routing() {
    for tool in tools("observer") {
        let mut input = tool.input_schema.clone();
        input["$schema"] = json!("https://json-schema.org/draft/2020-12/schema");
        validate_schema(&input)
            .unwrap_or_else(|error| panic!("{} input schema is invalid: {error}", tool.name));
        assert!(
            tool.input_schema["properties"][INSTANCE_ID_PROPERTY].is_object(),
            "{} declares the routing instance_id",
            tool.name
        );
        if let Some(output) = &tool.output_schema {
            validate_schema(output)
                .unwrap_or_else(|error| panic!("{} output schema is invalid: {error}", tool.name));
            // A tool execution error carries structured content too, and
            // clients validate it against the same schema: the error
            // branch must admit it.
            let error = ToolResult::control_error(
                &quantick_control::error::ControlError::invalid_request("nope"),
            );
            quantick_control::schema::validate_instance(
                output,
                error.structured_content.as_ref().unwrap(),
            )
            .unwrap_or_else(|problem| {
                panic!(
                    "{} output schema refuses its error branch: {problem}",
                    tool.name
                )
            });
        }
    }
}

#[test]
fn the_fake_describe_document_keeps_the_contracts_scope_shape() {
    // The search reads the scope's `id`; a fake that drifted to another
    // field name would make the search pass in tests and fail against
    // a running instance. Pin the fakes to the committed document.
    let describe = parse_schema(DESCRIBE_RESULT_SCHEMA);
    let scope_schema = json!({
        "$schema": describe["$schema"],
        "$ref": "#/$defs/SnapshotScopeDescriptor",
        "$defs": describe["$defs"],
    });
    let mut link = crate::fake::FakeLink::default();
    let id = InstanceId::from_bytes([9; 16]);
    link.add_instance(id.clone());
    let response = link
        .invoke(Some(&id), DESCRIBE_CAPABILITY, 1, json!({}))
        .unwrap();
    let ResponseOutcome::Success { result, .. } = response.outcome else {
        panic!("the fake describes itself");
    };
    let scopes = result["snapshot_scopes"].as_array().expect("scopes");
    assert!(!scopes.is_empty());
    for scope in scopes {
        quantick_control::schema::validate_instance(&scope_schema, scope).unwrap_or_else(
            |problem| panic!("fake scope {scope} drifted from the contract: {problem}"),
        );
    }
}

#[test]
fn the_named_reads_are_read_only_and_invoke_follows_the_ceiling() {
    for tool in tools("observer") {
        assert!(
            tool.annotations.read_only_hint,
            "{} is read-only",
            tool.name
        );
        assert!(!tool.annotations.destructive_hint);
        assert!(!tool.annotations.open_world_hint);
    }
    let invoke = tools("developer")
        .into_iter()
        .find(|tool| tool.name == INVOKE)
        .unwrap();
    assert!(!invoke.annotations.read_only_hint);
    assert!(invoke.annotations.destructive_hint);
    assert!(invoke.annotations.open_world_hint);
    let invoke = tools("annotator")
        .into_iter()
        .find(|tool| tool.name == INVOKE)
        .unwrap();
    assert!(!invoke.annotations.read_only_hint);
    assert!(!invoke.annotations.destructive_hint);
    assert!(!invoke.annotations.open_world_hint);
}

#[test]
fn the_tool_list_is_fixed_and_named_as_the_contract_says() {
    let names = tools("observer")
        .into_iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            DESCRIBE,
            GET_SNAPSHOT,
            GET_CHART_WINDOW,
            GET_DIAGNOSTICS,
            GET_SCENE,
            READ_EVENTS,
            WAIT_FOR_CHANGE,
            SEARCH_CAPABILITIES,
            INVOKE
        ]
    );
}

/// The two evidence tools moved up a tier with the scopes they need:
/// `observe.evidence` and `observe.screenshot` are ceilinged at the
/// analyst profile, so offering them to a connection that asked for the
/// read-only floor would advertise a tool certain to answer
/// `control.scope_denied` — withheld, reading as broken.
#[test]
fn the_private_reads_are_offered_to_the_analyst_ceiling_and_not_below_it() {
    let observer: Vec<String> = tools(OBSERVER_PROFILE)
        .into_iter()
        .map(|tool| tool.name)
        .collect();
    let analyst: Vec<String> = tools(ANALYST_PROFILE)
        .into_iter()
        .map(|tool| tool.name)
        .collect();
    for name in [CAPTURE_EVIDENCE, CAPTURE_CHART] {
        assert!(
            !observer.contains(&name.to_owned()),
            "{name} needs a scope the observer ceiling does not hold"
        );
        assert!(
            analyst.contains(&name.to_owned()),
            "{name} is what the analyst ceiling is for"
        );
    }
    for name in &observer {
        assert!(
            analyst.contains(name),
            "the analyst ceiling dropped {name}, which the tier below it has"
        );
    }
    let invoke = tools(ANALYST_PROFILE)
        .into_iter()
        .find(|tool| tool.name == INVOKE)
        .expect("every ceiling reaches the long tail");
    assert!(
        invoke.annotations.read_only_hint,
        "the analyst ceiling reads and does not write"
    );
    assert!(!invoke.annotations.destructive_hint);
    assert!(!invoke.annotations.open_world_hint);
}

/// The half of the evidence tier that has no named tool still has to be
/// reachable, or a client can take a bundle and never read it.
///
/// Contract section 8 names `quantick_capture_evidence` and no companion,
/// so the chunk read is long tail — which makes `quantick_invoke` the
/// whole of its surface, and worth a test rather than an assumption.
#[test]
fn a_bundle_is_read_back_through_invoke_since_the_contract_names_no_tool_for_it() {
    let mut link = crate::fake::FakeLink::default();
    let instance = InstanceId::from_bytes([6; 16]);
    link.add_instance(instance.clone());
    let result = call(
        &mut link,
        INVOKE,
        json!({
            "instance_id": instance.to_string(),
            "capability_id": EVIDENCE_READ_CAPABILITY,
            "capability_version": FIRST_CAPABILITY_VERSION,
            "input": { "evidence_id": "AAAAAAAAAAAAAAAAAAAAAA" },
        }),
    )
    .expect("invoke forwards");
    assert!(
        !result.is_error,
        "the chunk read is refused through invoke: {:?}",
        result.structured_content
    );
    assert_eq!(
        link.calls[0].capability_id, EVIDENCE_READ_CAPABILITY,
        "and it reaches the capability the application registers"
    );
}

#[test]
fn the_routing_id_is_validated_and_removed_before_forwarding() {
    let mut arguments = Map::new();
    arguments.insert("instance_id".to_owned(), json!("not-an-id"));
    assert_eq!(
        take_instance_id(&mut arguments).unwrap_err().code,
        INVALID_PARAMS
    );
    let id = InstanceId::from_bytes([3; 16]);
    let mut arguments = Map::new();
    arguments.insert("instance_id".to_owned(), json!(id.to_string()));
    arguments.insert("scopes".to_owned(), json!(["system.info"]));
    assert_eq!(take_instance_id(&mut arguments).unwrap(), Some(id));
    assert!(!arguments.contains_key("instance_id"));
    assert!(arguments.contains_key("scopes"));
}

/// The resolver's fixtures are hand-written, so this is what ties its keys
/// to the contract the application publishes: every capability row of the
/// committed describe document requires a string-typed ID and an integer
/// version under exactly the keys the resolver reads.
#[test]
fn the_version_resolution_reads_the_keys_the_describe_contract_requires() {
    let describe = parse_schema(DESCRIBE_RESULT_SCHEMA);
    let rows = &describe["properties"][DESCRIBED_CAPABILITIES_KEY];
    assert_eq!(rows["type"], "array", "capabilities is a list of rows");
    let reference = rows["items"]["$ref"]
        .as_str()
        .expect("capability rows are a named definition");
    let name = reference
        .strip_prefix("#/$defs/")
        .expect("a local definition");
    let row = &describe["$defs"][name];
    let required = row["required"].as_array().expect("required keys");
    for key in [CAPABILITY_ID_KEY, CAPABILITY_VERSION_KEY] {
        assert!(
            required.iter().any(|entry| entry == key),
            "the describe contract no longer requires `{key}` on a capability row"
        );
    }
    assert_eq!(row["properties"][CAPABILITY_VERSION_KEY]["type"], "integer");
    assert!(
        row["properties"][CAPABILITY_ID_KEY].is_object(),
        "the ID is a declared property"
    );
}

/// D20: the default is read from the instance's registry, one row per
/// version, whatever order the rows come in — never from a table here.
#[test]
fn an_omitted_version_is_the_highest_row_the_registry_lists_for_that_id() {
    let described = json!({
        "capabilities": [
            { "id": "layout.pane.resize", "version": 2 },
            { "id": "snapshot.read", "version": 1 },
            { "id": "layout.pane.resize", "version": 1 },
        ]
    });
    assert_eq!(
        newest_registered_version(&described, "layout.pane.resize"),
        Some(2)
    );
    assert_eq!(
        newest_registered_version(&described, "snapshot.read"),
        Some(1)
    );
    assert_eq!(
        newest_registered_version(&described, "paper.order.place"),
        None,
        "an unlisted ID has no newest version; the instance refuses it"
    );
    assert_eq!(newest_registered_version(&json!({}), "snapshot.read"), None);
}

#[test]
fn invoke_rejects_invalid_keys_before_discovery_or_dispatch() {
    for key in [
        json!(""),
        json!("\n"),
        json!("x".repeat(129)),
        json!("é"),
        json!(null),
        json!(1),
    ] {
        let mut link = crate::fake::FakeLink::default();
        let error = call(
            &mut link,
            INVOKE,
            json!({ "capability_id": "layout.tab.create", "idempotency_key": key }),
        )
        .unwrap_err();
        assert_eq!(error.code, INVALID_PARAMS);
        assert!(link.calls.is_empty());
    }
    let schema = invoke_schema();
    assert_eq!(schema["properties"]["idempotency_key"]["maxLength"], 128);
}

/// The version is read from one instance's registry, so the call goes to
/// that instance — never re-routed to whichever one is live a moment later.
#[test]
fn a_resolved_version_is_sent_to_the_instance_whose_registry_chose_it() {
    let mut link = crate::fake::FakeLink::default();
    let instance = InstanceId::from_bytes([4; 16]);
    link.add_instance(instance.clone());
    let result = call(
        &mut link,
        INVOKE,
        json!({ "capability_id": CHART_WINDOW_CAPABILITY, "payload": {} }),
    )
    .expect("invoke forwards");
    assert!(!result.is_error, "{:?}", result.structured_content);
    assert_eq!(link.calls.len(), 2, "one describe, then the call");
    assert_eq!(link.calls[0].capability_id, DESCRIBE_CAPABILITY);
    assert_eq!(link.calls[0].instance, None, "the caller named none");
    assert_eq!(link.calls[1].capability_id, CHART_WINDOW_CAPABILITY);
    assert_eq!(link.calls[1].capability_version, 1);
    assert_eq!(
        link.calls[1].instance,
        Some(instance),
        "the call is pinned to the instance that answered the describe"
    );
}

/// A link whose describe is refused — by the gateway under load, in the
/// response it answers, or by the transport itself — while it records
/// every other call it is asked to make.
struct DescribeRefused {
    by_transport: bool,
    invoked: Vec<(String, u32)>,
}

impl ControlLink for DescribeRefused {
    fn instances(&mut self) -> Result<crate::link::Instances, ControlError> {
        Ok(crate::link::Instances::default())
    }

    fn invoke(
        &mut self,
        _instance: Option<&InstanceId>,
        capability_id: &str,
        capability_version: u32,
        _payload: Value,
    ) -> Result<quantick_control::wire::ResponseEnvelope, ControlError> {
        let outcome = if capability_id == DESCRIBE_CAPABILITY {
            let busy = ControlError::new(
                quantick_control::id::ErrorCode::new(quantick_control::error::codes::BACKPRESSURE)
                    .expect("valid code"),
                "the gateway is at capacity",
                true,
            );
            if self.by_transport {
                return Err(busy);
            }
            ResponseOutcome::Failure { error: busy }
        } else {
            self.invoked
                .push((capability_id.to_owned(), capability_version));
            ResponseOutcome::Success { result: json!({}) }
        };
        Ok(quantick_control::wire::ResponseEnvelope {
            protocol_version: 1,
            request_id: quantick_control::id::RequestId::new("test").expect("valid id"),
            instance_id: InstanceId::from_bytes([5; 16]),
            capture_revision: None,
            module_revisions: Vec::new(),
            outcome,
            warnings: Vec::new(),
        })
    }
}

/// Version 1 of a `layout.*` call applies the change and then answers
/// `control.capability_unavailable`, so a describe refused under load and
/// papered over with version 1 would move a pane, report that it did not,
/// and move it again on the agent's retry. The caller gets describe's own
/// refusal, retryable as the gateway said, and nothing is invoked.
#[test]
fn a_refused_describe_is_returned_and_nothing_is_invoked() {
    for by_transport in [false, true] {
        let mut link = DescribeRefused {
            by_transport,
            invoked: Vec::new(),
        };
        let result = call(
            &mut link,
            INVOKE,
            json!({ "capability_id": "layout.pane.move", "payload": {} }),
        )
        .expect("a refusal is a tool result, not a protocol error");
        assert!(
            link.invoked.is_empty(),
            "a version-less call went ahead without describe (by_transport \
                 {by_transport}): {:?}",
            link.invoked
        );
        assert!(result.is_error, "describe's refusal was swallowed");
        let error = &result.structured_content.as_ref().expect("structured")["error"];
        assert_eq!(error["code"], quantick_control::error::codes::BACKPRESSURE);
        assert_eq!(error["retryable"], true);
    }
}

/// The default is part of the tool's published contract, so the tool
/// list has to say it rather than leave a client to find out.
#[test]
fn the_invoke_schema_publishes_the_newest_version_default() {
    let invoke = tools("observer")
        .into_iter()
        .find(|tool| tool.name == INVOKE)
        .expect("every ceiling lists quantick_invoke");
    let version = &invoke.input_schema["properties"]["capability_version"];
    assert!(
        version.get("default").is_none(),
        "a fixed default would contradict the registry-driven one"
    );
    let said = version["description"].as_str().expect("described");
    assert!(said.contains("Omitted: the newest version the instance registers"));
    assert!(invoke.description.contains("Omit capability_version"));
}
