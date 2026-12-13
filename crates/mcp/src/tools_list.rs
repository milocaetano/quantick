//! The tool list: each fixed tool's name, schemas and hints for one profile ceiling.

use serde_json::{Value, json};

use super::schema::{
    capability_output_schema, describe_output_schema, instance_only_schema, invoke_schema,
    parse_schema, search_schema, with_instance_routing,
};
use super::{
    ANNOTATE, ANNOTATION_INPUT_SCHEMA, ANNOTATION_REMOVE_INPUT_SCHEMA,
    ANNOTATION_REMOVE_RESULT_SCHEMA, ANNOTATION_RESULT_SCHEMA, ANNOTATOR_PROFILE,
    ATTACH_INPUT_SCHEMA, ATTACH_RESULT_SCHEMA, ATTACH_SCRIPT, CAPTURE_EVIDENCE, CHANNEL_PROPERTY,
    CHART_WINDOW_INPUT_SCHEMA, CHART_WINDOW_PAGE_SCHEMA, COCKPIT_PROFILE, DESCRIBE,
    DETACH_INPUT_SCHEMA, DETACH_RESULT_SCHEMA, DETACH_SCRIPT, EVENT_PAGE_SCHEMA,
    EVENTS_READ_INPUT_SCHEMA, EVENTS_WAIT_INPUT_SCHEMA, EVIDENCE_CAPTURE_INPUT_SCHEMA,
    EVIDENCE_MANIFEST_SCHEMA, GET_CHART_WINDOW, GET_DIAGNOSTICS, GET_SCENE, GET_SNAPSHOT, INVOKE,
    NOTIFY, NOTIFY_INPUT_SCHEMA, NOTIFY_RESULT_SCHEMA, OBJECT_PROPERTY, OBSERVER_PROFILE,
    READ_EVENTS, REMOVE_ANNOTATION, SCENE_INPUT_SCHEMA, SEARCH_CAPABILITIES,
    SNAPSHOT_CAPTURE_SCHEMA, SNAPSHOT_INPUT_SCHEMA, WAIT_FOR_CHANGE,
};
use crate::protocol::{Tool, ToolAnnotations};

/// The tool list for one profile ceiling. The named reads are read-only
/// whatever the ceiling; `quantick_invoke` takes the conservative hints of
/// contract §8 for the ceiling, because a cached tool list must never promise
/// less caution than the strongest capability it could reach.
pub fn tools(profile_ceiling: &str) -> Vec<Tool> {
    tools_with_recovery(profile_ceiling, false)
}

/// Recovery is an explicit cockpit opt-in, so its cached generic tool hint
/// must include timeline rebuilds and paper-position closure even before a grant.
pub fn tools_with_recovery(profile_ceiling: &str, allow_recovery: bool) -> Vec<Tool> {
    tools_with_sensitive_edits(profile_ceiling, allow_recovery)
}

/// Sensitive opt-ins include recovery and native indicator changes without undo.
pub fn tools_with_sensitive_edits(profile_ceiling: &str, allow_sensitive_edits: bool) -> Vec<Tool> {
    let mut invoke_annotations = match profile_ceiling {
        // Both read-only ceilings answer the same way: the analyst reads
        // more, and reading more is still reading.
        "observer" | "analyst" => ToolAnnotations {
            title: Some("Invoke a registered capability".to_owned()),
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        "annotator" => ToolAnnotations {
            title: Some("Invoke a registered capability".to_owned()),
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        // The cockpit ceiling reaches the annotate tier and the layout module
        // above it. Still not destructive: the `cockpit` effect declares
        // `allows_destructive: false`, and it means it — a chart taken off the
        // canvas keeps its drawings, its indicators and its bars, and comes
        // back with them. Falling through to the catch-all below would have
        // told every client that rearranging a window might delete something.
        "cockpit" => ToolAnnotations {
            title: Some("Invoke a registered capability".to_owned()),
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        _ => ToolAnnotations {
            title: Some("Invoke a registered capability".to_owned()),
            read_only_hint: false,
            destructive_hint: true,
            idempotent_hint: false,
            open_world_hint: true,
        },
    };
    if profile_ceiling == COCKPIT_PROFILE && allow_sensitive_edits {
        invoke_annotations.destructive_hint = true;
    }
    let mut tools = vec![
        Tool {
            name: DESCRIBE.to_owned(),
            title: "Describe the running Quantick instance".to_owned(),
            description: "Without instance_id: list the live Quantick instances this adapter can reach (empty, with a next step, when none is running — the adapter never starts one). With instance_id: an index of it — version, protocol, profile, scopes, limits, module IDs, capability and snapshot scope IDs, availability when not available. Call this first; a capability_id search gives schemas.".to_owned(),
            input_schema: instance_only_schema(),
            output_schema: Some(describe_output_schema()),
            annotations: ToolAnnotations::observer_read("Describe"),
        },
        Tool {
            name: GET_SNAPSHOT.to_owned(),
            title: "Capture a coherent snapshot of selected scopes".to_owned(),
            description: "One coherent capture of the requested snapshot scopes (for example system.info, workspace.summary, feed.status, chart.summary, health.summary, interaction.cursor, interaction.selection) taken in a single pass on the application thread, with one capture revision and every module revision it observed. Scopes not requested are listed as omitted. Use quantick_describe to learn the registered scope IDs.".to_owned(),
            input_schema: with_instance_routing(parse_schema(SNAPSHOT_INPUT_SCHEMA)),
            output_schema: Some(capability_output_schema(parse_schema(SNAPSHOT_CAPTURE_SCHEMA))),
            annotations: ToolAnnotations::observer_read("Snapshot"),
        },
        Tool {
            name: GET_CHART_WINDOW.to_owned(),
            title: "Read a page of closed bars from one chart pane".to_owned(),
            description: "A paginated, append-only read of closed bars for one tab and pane: OHLC, volume, delta, trade count and timestamps as exact decimal strings. The first call sends a query; later pages send the same query plus the cursor it returned. The in-progress bar belongs to the snapshot's chart.summary scope, not to this series.".to_owned(),
            input_schema: with_instance_routing(parse_schema(CHART_WINDOW_INPUT_SCHEMA)),
            output_schema: Some(capability_output_schema(parse_schema(CHART_WINDOW_PAGE_SCHEMA))),
            annotations: ToolAnnotations::observer_read("Chart window"),
        },
        Tool {
            name: GET_DIAGNOSTICS.to_owned(),
            title: "Read health and diagnostics".to_owned(),
            description: "The bounded structured health view of the running instance: frame timing, feed arrival, order-flow engine state, worker and queue metrics, and recent error counts — the scopes a stalled-feed or slow-frame investigation starts from.".to_owned(),
            input_schema: instance_only_schema(),
            output_schema: Some(capability_output_schema(parse_schema(SNAPSHOT_CAPTURE_SCHEMA))),
            annotations: ToolAnnotations::observer_read("Diagnostics"),
        },
        Tool {
            name: GET_SCENE.to_owned(),
            title: "Read what is on screen, as named controls".to_owned(),
            description: "Read the target window's semantic scene: visible tabs, toolbar controls, drawing rail, dock tabs and chart canvases, with stable IDs, owners, selection, geometry and coded availability. Optional window_id pins a live target at UI admission; omission pins the focused window. Missing or closed targets are refused. Bounds use logical points; apply the screenshot scale factor to obtain pixels. Coverage names unrecorded controls and bounds.".to_owned(),
            input_schema: with_instance_routing(parse_schema(SCENE_INPUT_SCHEMA)),
            output_schema: Some(capability_output_schema(parse_schema(SNAPSHOT_CAPTURE_SCHEMA))),
            annotations: ToolAnnotations::observer_read("Scene"),
        },
        Tool {
            name: READ_EVENTS.to_owned(),
            title: "Read the semantic event journal".to_owned(),
            description: "A page of the bounded semantic event journal — tab, focus and selection changes, feed connection and market changes, replay state, human marks — after a cursor or from an explicit start (oldest or latest). Each page returns the next cursor and says when older events were dropped. Marks carry the fully resolved target the user pointed at.".to_owned(),
            input_schema: with_instance_routing(parse_schema(EVENTS_READ_INPUT_SCHEMA)),
            output_schema: Some(capability_output_schema(parse_schema(EVENT_PAGE_SCHEMA))),
            annotations: ToolAnnotations::observer_read("Read events"),
        },
        Tool {
            name: WAIT_FOR_CHANGE.to_owned(),
            title: "Wait for the journal to move".to_owned(),
            description: "Parks until the event journal moves past the cursor or timeout_ms elapses (at most 30 s), then returns the page that completes the call; timed_out says which. This is how a client watches the user point in real time instead of polling: wait, read the mark, answer about that bar and no other.".to_owned(),
            input_schema: with_instance_routing(parse_schema(EVENTS_WAIT_INPUT_SCHEMA)),
            output_schema: Some(capability_output_schema(parse_schema(EVENT_PAGE_SCHEMA))),
            annotations: ToolAnnotations::observer_read("Wait for change"),
        },
        Tool {
            name: SEARCH_CAPABILITIES.to_owned(),
            title: "Search the registered capabilities and snapshot scopes".to_owned(),
            description: "Find capabilities and snapshot scopes by a substring of their ID, title, description or module, as the running instance currently registers them — with availability and the reason when one is unavailable. capability_id: only its describe entry plus effective_scopes. The long tail is reached with quantick_invoke.".to_owned(),
            input_schema: search_schema(),
            output_schema: None,
            annotations: ToolAnnotations::observer_read("Search capabilities"),
        },
        Tool {
            name: INVOKE.to_owned(),
            title: "Invoke a registered capability by ID".to_owned(),
            description: "Execute one registered capability by ID and version with its declared input. Omit capability_version to call the newest version the instance registers for that ID; the result's capability_version says which one answered. Availability, permission, revision and idempotency rules are enforced by the instance exactly as for the named tools, whatever this connection's ceiling: a capability ID the trader did not grant is refused with control.permission_denied. Use quantick_describe or quantick_search_capabilities to learn which IDs and versions this instance registers.".to_owned(),
            input_schema: invoke_schema(),
            output_schema: None,
            annotations: invoke_annotations,
        },
    ];
    // Every ceiling that contains the analyst, which is every ceiling above
    // the floor — said as "not the floor" rather than as a list, because a
    // tier added above this one must not silently lose a tool: that is how
    // the cockpit ceiling once dropped `quantick_annotate`. Both tools reach
    // a capability the observer's ceiling no longer holds, and a tool certain
    // to answer `control.scope_denied` reads to a client as broken rather
    // than withheld.
    if profile_ceiling != OBSERVER_PROFILE {
        tools.extend(private_read_tools());
    }
    // Every ceiling that *contains* the annotator, not the annotator alone.
    // The profiles are a chain, so a client that moves up a tier must never
    // lose a tool it had — matched by name, the cockpit ceiling silently
    // dropped `quantick_annotate` and the rest of the write tier.
    if matches!(profile_ceiling, ANNOTATOR_PROFILE | COCKPIT_PROFILE) {
        tools.extend(annotate_tools());
    }
    tools
}

/// The reads the analyst ceiling adds: an evidence bundle, and a picture of
/// the window. Both require scopes ceilinged at the analyst tier, so neither
/// is offered to a connection that asked for the read-only floor.
fn private_read_tools() -> Vec<Tool> {
    vec![
        Tool {
            name: CAPTURE_EVIDENCE.to_owned(),
            title: "Capture an investigation bundle".to_owned(),
            description: "Freeze the named snapshot scopes, the semantic events around them and the effective configuration into one hashed, redacted bundle held in memory for a bounded time, and answer with its manifest: an evidence_id, an integrity digest, how many chunks it takes, what it covers and — as codes, never prose — what it does not. Ask for screenshot: true (needs the observe.screenshot scope) to include a picture of the window stamped with the same capture revision as the scene, so every named control maps to a rectangle of that image; the window tells the trader when one is taken. Read the bundle back with quantick_invoke on evidence.capture's companion capability evidence.read, page by page, concatenating the chunks into the canonical JSON the digest attests. Nothing is written to disk.".to_owned(),
            input_schema: with_instance_routing(parse_schema(EVIDENCE_CAPTURE_INPUT_SCHEMA)),
            output_schema: Some(capability_output_schema(parse_schema(EVIDENCE_MANIFEST_SCHEMA))),
            annotations: ToolAnnotations::observer_read("Capture evidence"),
        },
        crate::capture_chart::tool(with_instance_routing(parse_schema(SCENE_INPUT_SCHEMA))),
    ]
}

/// The tools a connection holding the annotator profile also gets: the half
/// of the loop that answers on the chart. Each maps to exactly one registered
/// capability — the routing property picks which — so nothing here is a
/// second vocabulary beside the instance's own IDs.
fn annotate_tools() -> Vec<Tool> {
    vec![
        Tool {
            name: ANNOTATE.to_owned(),
            title: "Place a label, an arrow or a zone on the chart".to_owned(),
            description: "Add one object to a chart at market-time and price coordinates — the ones chart.window.read and the cursor report. `object` picks what to place: a label (one anchor, carries text), an arrow or a zone (two anchors each). The object is visibly attributed to this client wherever the trader sees it, and either of you can remove it in one action.".to_owned(),
            input_schema: with_routing_choice(
                parse_schema(ANNOTATION_INPUT_SCHEMA),
                OBJECT_PROPERTY,
                &["label", "arrow", "zone"],
                "Which object to place.",
            ),
            output_schema: Some(capability_output_schema(parse_schema(ANNOTATION_RESULT_SCHEMA))),
            annotations: annotate_write("Annotate the chart"),
        },
        Tool {
            name: REMOVE_ANNOTATION.to_owned(),
            title: "Remove an annotation this client placed".to_owned(),
            description: "Remove one object by the annotation_id an annotate call returned. Only objects placed by an operator can be removed this way: an object the trader drew by hand is refused, whatever ID is asked for.".to_owned(),
            input_schema: with_instance_routing(parse_schema(ANNOTATION_REMOVE_INPUT_SCHEMA)),
            output_schema: Some(capability_output_schema(parse_schema(
                ANNOTATION_REMOVE_RESULT_SCHEMA,
            ))),
            annotations: annotate_write("Remove an annotation"),
        },
        Tool {
            name: NOTIFY.to_owned(),
            title: "Get the trader's attention".to_owned(),
            description: "Raise one notification: `popup` opens a small window over the chart, `toast` posts a line to the acknowledgement lane, `sound` asks the platform for its alert sound and needs a scope of its own that is off by default. Every channel is attributed to this client and is rate limited; none of them can be taken back, so use them when the chart alone will not do.".to_owned(),
            input_schema: with_routing_choice(
                parse_schema(NOTIFY_INPUT_SCHEMA),
                CHANNEL_PROPERTY,
                &["popup", "toast", "sound"],
                "Which channel the notification arrives on.",
            ),
            output_schema: Some(capability_output_schema(parse_schema(NOTIFY_RESULT_SCHEMA))),
            annotations: annotate_write("Notify the trader"),
        },
        Tool {
            name: ATTACH_SCRIPT.to_owned(),
            title: "Compile and attach a Quantick Pine indicator".to_owned(),
            description: "Compile Quantick Pine source and attach the indicator it produces to the focused pane. A script that does not compile is refused with its diagnostics as structured data — stable code, byte span, line, column, message and notes — so the next attempt can fix the exact span. Returns the slot id to detach with.".to_owned(),
            input_schema: with_instance_routing(parse_schema(ATTACH_INPUT_SCHEMA)),
            output_schema: Some(capability_output_schema(parse_schema(ATTACH_RESULT_SCHEMA))),
            annotations: annotate_write("Attach a script"),
        },
        Tool {
            name: DETACH_SCRIPT.to_owned(),
            title: "Detach a script indicator".to_owned(),
            description: "Remove one indicator slot this client attached, leaving the pane as it was before.".to_owned(),
            input_schema: with_instance_routing(parse_schema(DETACH_INPUT_SCHEMA)),
            output_schema: Some(capability_output_schema(parse_schema(DETACH_RESULT_SCHEMA))),
            annotations: annotate_write("Detach a script"),
        },
    ]
}

/// The annotations of a tier that writes but never destroys and never
/// repeats: not read-only, not destructive, not idempotent (two identical
/// calls place two objects), closed world.
fn annotate_write(title: &str) -> ToolAnnotations {
    ToolAnnotations {
        title: Some(title.to_owned()),
        read_only_hint: false,
        destructive_hint: false,
        idempotent_hint: false,
        open_world_hint: false,
    }
}

/// A committed input document plus the instance routing and one required
/// choice property that picks the capability behind the tool.
fn with_routing_choice(
    schema: Value,
    property: &str,
    choices: &[&str],
    description: &str,
) -> Value {
    let mut schema = with_instance_routing(schema);
    if let Some(object) = schema.as_object_mut() {
        if let Some(properties) = object.get_mut("properties").and_then(Value::as_object_mut) {
            properties.insert(
                property.to_owned(),
                json!({
                    "type": "string",
                    "enum": choices,
                    "description": description,
                }),
            );
        }
        if let Some(required) = object.get_mut("required").and_then(Value::as_array_mut) {
            required.push(Value::String(property.to_owned()));
        } else {
            object.insert(
                "required".to_owned(),
                Value::Array(vec![Value::String(property.to_owned())]),
            );
        }
    }
    schema
}
