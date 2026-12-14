use super::*;
use quantick_control::error::codes;

use super::schema::describe_output_schema;

/// Rearranging a canvas is not destructive, and the tool list has to say
/// so. An unknown ceiling falls to the conservative catch-all, which marks
/// `quantick_invoke` destructive — right for a ceiling nobody has reasoned
/// about, wrong for this one: the `cockpit` effect declares
/// `allows_destructive: false`, and a chart taken off the canvas keeps its
/// drawings, its indicators and its bars.
#[test]
fn the_cockpit_ceiling_does_not_promise_a_destructive_invoke() {
    let invoke = tools("cockpit")
        .into_iter()
        .find(|tool| tool.name == INVOKE)
        .expect("every ceiling lists quantick_invoke");
    let annotations = invoke.annotations;
    assert!(
        !annotations.destructive_hint,
        "the cockpit ceiling fell through to the catch-all, telling every \
             client that rearranging a window might delete something"
    );
    assert!(!annotations.read_only_hint, "it does write");
    assert!(!annotations.open_world_hint);
}

/// The cockpit ceiling is a superset of the annotator's, so it must offer
/// at least the same tools — a client that moves up a tier never loses a
/// capability it had.
#[test]
fn the_cockpit_ceiling_offers_every_tool_the_annotator_has() {
    let annotator: Vec<String> = tools("annotator").into_iter().map(|t| t.name).collect();
    let cockpit: Vec<String> = tools("cockpit").into_iter().map(|t| t.name).collect();
    for name in &annotator {
        assert!(
            cockpit.contains(name),
            "the cockpit ceiling dropped {name}, which the tier below it has"
        );
    }
}

/// A fake instance registering chart.window.read at v1 (canned) and v2
/// (with schemas), so the lookup has a version to select.
fn catalog() -> crate::fake::FakeLink {
    let mut link = crate::fake::FakeLink::default();
    link.add_instance(InstanceId::from_bytes([6; 16]));
    link.extra_capabilities.push(json!({
        "id": CHART_WINDOW_CAPABILITY,
        "version": 2,
        "title": "Chart window v2",
        "description": "Read closed bars",
        "module": "chart",
        "input_schema": { "type": "object", "properties": { "pane": { "type": "string" } } },
        "output_schema": { "type": "object" },
        "availability": { "status": "unavailable", "reason_code": "chart.no_pane" },
        "required_permissions": ["observe", "observe.chart"]
    }));
    link
}

fn structured(result: ToolResult) -> Value {
    result.structured_content.expect("structured content")
}

#[test]
fn the_lookup_returns_describes_entry_for_the_selected_version() {
    for (version, expected) in [(None, 2), (Some(1), 1), (Some(2), 2)] {
        let mut link = catalog();
        let mut arguments = json!({ "capability_id": CHART_WINDOW_CAPABILITY });
        if let Some(version) = version {
            arguments["capability_version"] = json!(version);
        }
        let found = structured(call(&mut link, SEARCH_CAPABILITIES, arguments).unwrap());
        let id = InstanceId::from_bytes([6; 16]);
        let described = structured(
            call(
                &mut link,
                INVOKE,
                json!({ "instance_id": id.to_string(), "capability_id": DESCRIBE_CAPABILITY }),
            )
            .unwrap(),
        );
        let entry = described["result"]["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == CHART_WINDOW_CAPABILITY && row["version"] == expected)
            .expect("describe lists the version");
        assert_eq!(&found["capability"], entry, "version {version:?}");
        assert_eq!(
            found["effective_scopes"], described["result"]["effective_scopes"],
            "version {version:?}"
        );
        assert_eq!(found["instance_id"], json!(id), "version {version:?}");
    }
}

fn described_index(link: &mut crate::fake::FakeLink) -> Value {
    let id = InstanceId::from_bytes([6; 16]);
    structured(call(link, DESCRIBE, json!({ "instance_id": id.to_string() })).unwrap())
}

/// The committed catalog is the whole registry the application publishes:
/// its index names each registered version once and repeats none of the
/// prose or schemas a `capability_id` lookup carries.
#[test]
fn the_describe_index_lists_each_registered_version_once_without_prose_or_schemas() {
    let published: Value = serde_json::from_str(include_str!(
        "../../../schemas/control/observer-capability-catalog-v1.json"
    ))
    .expect("the catalog parses");
    let mut link = catalog();
    link.describe = Some(published.clone());
    let index = described_index(&mut link);
    let rows = index["result"]["capabilities"].as_array().expect("rows");
    let key = |row: &Value| format!("{}@{}", row["id"], row["version"]);
    let registered = published["capabilities"].as_array().expect("registry");
    assert_eq!(rows.len(), registered.len());
    for capability in registered {
        let listed = rows
            .iter()
            .filter(|row| key(row) == key(capability))
            .count();
        assert_eq!(listed, 1, "{} is listed {listed} times", key(capability));
    }
    let scopes = index["result"]["snapshot_scopes"]
        .as_array()
        .expect("scopes");
    assert_eq!(
        scopes.len(),
        published["snapshot_scopes"].as_array().unwrap().len()
    );
    for row in rows.iter().chain(scopes) {
        assert_eq!(
            row.as_object()
                .unwrap()
                .keys()
                .filter(|key| {
                    ["input_schema", "output_schema", "description", "schema"]
                        .contains(&key.as_str())
                })
                .count(),
            0,
            "{row} repeats what the lookup carries"
        );
    }
    assert_eq!(
        index["result"]["module_ids"].as_array().unwrap().len(),
        published["modules"].as_array().unwrap().len()
    );
}

/// Availability is listed only when it is news, and the index is what the
/// published output schema promises.
#[test]
fn the_describe_index_carries_only_unavailable_states_and_matches_its_schema() {
    let mut link = catalog();
    link.extra_capabilities[0]["effect"] = json!("observe");
    let index = described_index(&mut link);
    let rows = index["result"]["capabilities"].as_array().expect("rows");
    assert_eq!(
        rows[2],
        json!({
            "id": CHART_WINDOW_CAPABILITY, "version": 2, "title": "Chart window v2", "effect": "observe",
            "availability": { "status": "unavailable", "reason_code": "chart.no_pane" }
        })
    );
    assert!(rows[0].get("availability").is_none(), "{}", rows[0]);
    assert_eq!(index["result"]["module_ids"], json!(["control", "chart"]));
    assert_eq!(index["instance_id"], json!(InstanceId::from_bytes([6; 16])));
    quantick_control::schema::validate_instance(&describe_output_schema(), &index)
        .unwrap_or_else(|problem| panic!("the index breaks its schema: {problem}"));
}

#[test]
fn registering_unrelated_capabilities_does_not_grow_the_lookup() {
    let lookup = |link: &mut crate::fake::FakeLink| {
        let found = call(
            link,
            SEARCH_CAPABILITIES,
            json!({ "capability_id": CHART_WINDOW_CAPABILITY }),
        )
        .unwrap();
        serde_json::to_string(&structured(found)).unwrap()
    };
    let mut link = catalog();
    let before = lookup(&mut link);
    for index in 0..50 {
        link.extra_capabilities.push(json!({
            "id": format!("unrelated.cap{index}"),
            "version": 1,
            "title": "Unrelated",
            "description": "Another module's capability",
            "module": "unrelated",
            "input_schema": { "type": "object" },
            "output_schema": { "type": "object" },
            "availability": { "status": "available" },
            "required_permissions": ["observe"]
        }));
    }
    assert_eq!(lookup(&mut link), before);
}

#[test]
fn an_unregistered_id_or_version_is_capability_unknown() {
    for arguments in [
        json!({ "capability_id": "paper.order.place" }),
        json!({ "capability_id": CHART_WINDOW_CAPABILITY, "capability_version": 9 }),
    ] {
        let result = call(&mut catalog(), SEARCH_CAPABILITIES, arguments.clone())
            .expect("a refusal is a tool result");
        assert!(result.is_error, "{arguments}");
        assert_eq!(
            structured(result)["error"]["code"],
            codes::CAPABILITY_UNKNOWN,
            "{arguments}"
        );
    }
}

/// The lookup and the gateway are one door: a retired name answers the same
/// refusal in both, with its successors, not a bare "unknown".
#[test]
fn a_retired_id_is_capability_retired_with_its_successors() {
    let result = call(
        &mut catalog(),
        SEARCH_CAPABILITIES,
        json!({ "capability_id": "workspace.save" }),
    )
    .expect("a refusal is a tool result");
    assert!(result.is_error);
    let error = structured(result)["error"].clone();
    assert_eq!(error["code"], codes::CAPABILITY_RETIRED);
    assert!(error["message"].as_str().unwrap().contains("desk.save"));
    assert_eq!(
        error["details"]["successors"],
        json!(["desk.save", "workspace.save_to"])
    );
}

#[test]
fn malformed_lookup_arguments_are_refused_before_discovery() {
    for arguments in [
        json!({ "capability_id": CHART_WINDOW_CAPABILITY, "query": "chart" }),
        json!({ "capability_id": CHART_WINDOW_CAPABILITY, "module": "chart" }),
        json!({ "capability_version": 1 }),
        json!({ "capability_id": 7 }),
        json!({ "capability_id": CHART_WINDOW_CAPABILITY, "capability_version": 0 }),
    ] {
        let mut link = catalog();
        assert!(
            call(&mut link, SEARCH_CAPABILITIES, arguments.clone()).is_err(),
            "{arguments}"
        );
        assert!(link.calls.is_empty(), "{arguments} reached the instance");
    }
}
