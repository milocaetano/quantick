//! The fixed observer tool set, and how each tool maps to a capability.
//!
//! Plan §7.1: a small, stable set of named tools for the paths used constantly,
//! plus `quantick_search_capabilities` and `quantick_invoke` for the long
//! tail. The list never changes shape with application state; availability
//! is reported by `quantick_describe` and `quantick_search_capabilities` from
//! the registry the running instance publishes.
//!
//! Every instance-bound tool takes an optional routing `instance_id` that is
//! removed here before the payload reaches the gateway (contract §8), so the
//! capability's own input schema — committed under `schemas/control/` and
//! embedded below — validates exactly what the application registered.

use std::collections::BTreeMap;

use quantick_control::error::{ControlError, codes};
use quantick_control::id::{ErrorCode, IdempotencyKey, InstanceId, static_id};
use quantick_control::limits::CONTROL_IDEMPOTENCY_KEY_MAX_BYTES;
use quantick_control::wire::ResponseOutcome;
use serde_json::{Map, Value, json};

use crate::{
    jsonrpc::{INVALID_PARAMS, RpcError},
    link::ControlLink,
    protocol::{Tool, ToolAnnotations, ToolResult},
};

pub const DESCRIBE: &str = "quantick_describe";
pub const GET_SNAPSHOT: &str = "quantick_get_snapshot";
pub const GET_CHART_WINDOW: &str = "quantick_get_chart_window";
pub const GET_DIAGNOSTICS: &str = "quantick_get_diagnostics";
pub const GET_SCENE: &str = "quantick_get_scene";
pub const CAPTURE_EVIDENCE: &str = "quantick_capture_evidence";
pub use crate::capture_chart::{
    CAPTURE_CHART, EVIDENCE_CAPTURE_CAPABILITY, EVIDENCE_READ_CAPABILITY,
};
pub const READ_EVENTS: &str = "quantick_read_events";
pub const WAIT_FOR_CHANGE: &str = "quantick_wait_for_change";
pub const SEARCH_CAPABILITIES: &str = "quantick_search_capabilities";
pub const INVOKE: &str = "quantick_invoke";
/// The annotate tier's tools. They are listed only for a connection whose
/// ceiling is the annotator profile: a tool list that offers what the trader
/// never granted is a promise the instance will refuse.
pub const ANNOTATE: &str = "quantick_annotate";
pub const REMOVE_ANNOTATION: &str = "quantick_remove_annotation";
pub const NOTIFY: &str = "quantick_notify";
pub const ATTACH_SCRIPT: &str = "quantick_attach_script";
pub const DETACH_SCRIPT: &str = "quantick_detach_script";

/// The registered capabilities the named tools resolve to. Same IDs the
/// application's observer contract registers; `quantick_invoke` reaches any
/// other by name.
pub const DESCRIBE_CAPABILITY: &str = "control.describe";
pub const SNAPSHOT_CAPABILITY: &str = "snapshot.read";
pub const CHART_WINDOW_CAPABILITY: &str = "chart.window.read";
pub const DIAGNOSTICS_CAPABILITY: &str = "health.diagnostics.read";
pub const SCENE_CAPABILITY: &str = "scene.read";
const SCENE_INPUT_SCHEMA: &str =
    include_str!("../../../schemas/control/observer-scene-read-input-v1.schema.json");
pub const EVENTS_READ_CAPABILITY: &str = "events.read";
pub const EVENTS_WAIT_CAPABILITY: &str = "events.wait";
pub const LABEL_CAPABILITY: &str = "annotate.label.create";
pub const ARROW_CAPABILITY: &str = "annotate.arrow.create";
pub const ZONE_CAPABILITY: &str = "annotate.zone.create";
pub const REMOVE_CAPABILITY: &str = "annotate.remove";
pub const POPUP_CAPABILITY: &str = "notify.popup";
pub const TOAST_CAPABILITY: &str = "notify.toast";
pub const SOUND_CAPABILITY: &str = "notify.sound";
pub const ATTACH_SCRIPT_CAPABILITY: &str = "indicator.script.attach";
pub const DETACH_SCRIPT_CAPABILITY: &str = "indicator.script.detach";

/// The profile whose ceiling admits the annotate tier.
pub const ANNOTATOR_PROFILE: &str = "annotator";
/// The ceiling above the annotator: it may rearrange the canvas as well.
pub const COCKPIT_PROFILE: &str = "cockpit";
/// The read-only floor every other ceiling is treated as.
pub const OBSERVER_PROFILE: &str = "observer";
/// The read-only ceiling above the floor: it also reads the trader's private
/// session data — the paper account, their own words, redacted logs, evidence
/// bundles and screenshots — and writes nothing.
pub const ANALYST_PROFILE: &str = "analyst";
/// The routing property that picks which object an annotation places, and
/// which channel a notification arrives on. Removed before the payload is
/// validated, exactly as `instance_id` is.
const OBJECT_PROPERTY: &str = "object";
const CHANNEL_PROPERTY: &str = "channel";

/// Every first-generation observer capability is registered at version 1.
/// The named tools stay on it, since the schemas they embed are the v1
/// documents. `quantick_invoke` falls back to it only for an ID the
/// instance's registry does not list, so the call itself meets the
/// instance's `control.capability_unknown`.
const FIRST_CAPABILITY_VERSION: u32 = 1;

const INSTANCE_ID_PROPERTY: &str = "instance_id";
/// Counted in characters, as JSON Schema's `maxLength` is.
const SEARCH_QUERY_MAX_CHARS: usize = 128;
/// The search argument that switches to the exact-ID lookup.
const LOOKUP_ID_PROPERTY: &str = "capability_id";

/// The committed contract documents these tools embed, so the tool list
/// describes exactly what the application validates. Regenerated and
/// snapshot-tested on the application side; this crate only carries them.
const SNAPSHOT_INPUT_SCHEMA: &str =
    include_str!("../../../schemas/control/observer-snapshot-read-input-v1.schema.json");
const CHART_WINDOW_INPUT_SCHEMA: &str =
    include_str!("../../../schemas/control/observer-chart-window-input-v1.schema.json");
const DESCRIBE_RESULT_SCHEMA: &str =
    include_str!("../../../schemas/control/observer-describe-result-v1.schema.json");
const SNAPSHOT_CAPTURE_SCHEMA: &str =
    include_str!("../../../schemas/control/observer-snapshot-capture-v1.schema.json");
const CHART_WINDOW_PAGE_SCHEMA: &str =
    include_str!("../../../schemas/control/observer-chart-window-page-v1.schema.json");
/// The contract's error document: every tool with an output schema admits
/// it as the error branch, so a tool execution error's structured content
/// validates against the declared schema. MCP clients validate
/// `structuredContent` whenever it is present, error or not.
const CONTROL_ERROR_SCHEMA: &str =
    include_str!("../../../schemas/control/control-error-v1.schema.json");
const EVIDENCE_CAPTURE_INPUT_SCHEMA: &str =
    include_str!("../../../schemas/control/evidence-capture-input-v1.schema.json");
const EVIDENCE_MANIFEST_SCHEMA: &str =
    include_str!("../../../schemas/control/evidence-manifest-v1.schema.json");
const EVENTS_READ_INPUT_SCHEMA: &str =
    include_str!("../../../schemas/control/observer-events-read-input-v1.schema.json");
const EVENTS_WAIT_INPUT_SCHEMA: &str =
    include_str!("../../../schemas/control/observer-events-wait-input-v1.schema.json");
const EVENT_PAGE_SCHEMA: &str =
    include_str!("../../../schemas/control/observer-event-page-v1.schema.json");
const ANNOTATION_INPUT_SCHEMA: &str =
    include_str!("../../../schemas/control/annotate-object-input-v1.schema.json");
const ANNOTATION_RESULT_SCHEMA: &str =
    include_str!("../../../schemas/control/annotate-object-result-v1.schema.json");
const ANNOTATION_REMOVE_INPUT_SCHEMA: &str =
    include_str!("../../../schemas/control/annotate-remove-input-v1.schema.json");
const ANNOTATION_REMOVE_RESULT_SCHEMA: &str =
    include_str!("../../../schemas/control/annotate-remove-result-v1.schema.json");
const NOTIFY_INPUT_SCHEMA: &str =
    include_str!("../../../schemas/control/notify-input-v1.schema.json");
const NOTIFY_RESULT_SCHEMA: &str =
    include_str!("../../../schemas/control/notify-result-v1.schema.json");
const ATTACH_INPUT_SCHEMA: &str =
    include_str!("../../../schemas/control/indicator-script-attach-input-v1.schema.json");
const ATTACH_RESULT_SCHEMA: &str =
    include_str!("../../../schemas/control/indicator-script-attach-result-v1.schema.json");
const DETACH_INPUT_SCHEMA: &str =
    include_str!("../../../schemas/control/indicator-script-detach-input-v1.schema.json");
const DETACH_RESULT_SCHEMA: &str =
    include_str!("../../../schemas/control/indicator-script-detach-result-v1.schema.json");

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

/// Execute one tool call. Protocol-level problems (unknown tool, arguments
/// that are not an object, an unusable instance_id) are JSON-RPC errors;
/// everything the instance or the transport refuses is a tool execution
/// error carrying the structured control error.
pub fn call(
    link: &mut dyn ControlLink,
    name: &str,
    arguments: Value,
) -> Result<ToolResult, RpcError> {
    let mut arguments = match arguments {
        Value::Object(arguments) => arguments,
        Value::Null => Map::new(),
        _ => {
            return Err(RpcError::new(
                INVALID_PARAMS,
                "tool arguments must be a JSON object",
            ));
        }
    };
    let instance = take_instance_id(&mut arguments)?;
    match name {
        DESCRIBE => match instance {
            None => match link.instances() {
                Ok(instances) => Ok(ToolResult::structured(
                    serde_json::to_value(instances).map_err(internal)?,
                )),
                Err(error) => Ok(ToolResult::control_error(&error)),
            },
            Some(id) => match link.invoke(
                Some(&id),
                DESCRIBE_CAPABILITY,
                FIRST_CAPABILITY_VERSION,
                json!({}),
            ) {
                Ok(mut response) => {
                    if let ResponseOutcome::Success { result } = &mut response.outcome {
                        *result = describe_index(result);
                    }
                    Ok(result_of(response, None))
                }
                Err(error) => Ok(ToolResult::control_error(&error)),
            },
        },
        GET_SNAPSHOT => forward(
            link,
            instance.as_ref(),
            SNAPSHOT_CAPABILITY,
            Value::Object(arguments),
        ),
        GET_CHART_WINDOW => forward(
            link,
            instance.as_ref(),
            CHART_WINDOW_CAPABILITY,
            Value::Object(arguments),
        ),
        GET_DIAGNOSTICS => forward(
            link,
            instance.as_ref(),
            DIAGNOSTICS_CAPABILITY,
            Value::Object(arguments),
        ),
        GET_SCENE => forward(
            link,
            instance.as_ref(),
            SCENE_CAPABILITY,
            Value::Object(arguments),
        ),
        CAPTURE_EVIDENCE => forward(
            link,
            instance.as_ref(),
            EVIDENCE_CAPTURE_CAPABILITY,
            Value::Object(arguments),
        ),
        CAPTURE_CHART => {
            let input: crate::capture_chart::CaptureInput =
                serde_json::from_value(Value::Object(arguments))
                    .map_err(|error| RpcError::new(INVALID_PARAMS, error.to_string()))?;
            Ok(crate::capture_chart::call(
                link,
                instance.as_ref(),
                input.window_id,
            ))
        }
        READ_EVENTS => forward(
            link,
            instance.as_ref(),
            EVENTS_READ_CAPABILITY,
            Value::Object(arguments),
        ),
        WAIT_FOR_CHANGE => forward(
            link,
            instance.as_ref(),
            EVENTS_WAIT_CAPABILITY,
            Value::Object(arguments),
        ),
        ANNOTATE => {
            let capability = match take_choice(&mut arguments, OBJECT_PROPERTY)?.as_str() {
                "label" => LABEL_CAPABILITY,
                "arrow" => ARROW_CAPABILITY,
                "zone" => ZONE_CAPABILITY,
                other => {
                    return Err(RpcError::new(
                        INVALID_PARAMS,
                        format!("object must be label, arrow or zone, not `{other}`"),
                    ));
                }
            };
            forward(
                link,
                instance.as_ref(),
                capability,
                Value::Object(arguments),
            )
        }
        REMOVE_ANNOTATION => forward(
            link,
            instance.as_ref(),
            REMOVE_CAPABILITY,
            Value::Object(arguments),
        ),
        NOTIFY => {
            let capability = match take_choice(&mut arguments, CHANNEL_PROPERTY)?.as_str() {
                "popup" => POPUP_CAPABILITY,
                "toast" => TOAST_CAPABILITY,
                "sound" => SOUND_CAPABILITY,
                other => {
                    return Err(RpcError::new(
                        INVALID_PARAMS,
                        format!("channel must be popup, toast or sound, not `{other}`"),
                    ));
                }
            };
            forward(
                link,
                instance.as_ref(),
                capability,
                Value::Object(arguments),
            )
        }
        ATTACH_SCRIPT => forward(
            link,
            instance.as_ref(),
            ATTACH_SCRIPT_CAPABILITY,
            Value::Object(arguments),
        ),
        DETACH_SCRIPT => forward(
            link,
            instance.as_ref(),
            DETACH_SCRIPT_CAPABILITY,
            Value::Object(arguments),
        ),
        SEARCH_CAPABILITIES => search(link, instance.as_ref(), &arguments),
        INVOKE => {
            let idempotency_key = take_idempotency_key(&mut arguments)?;
            let capability_id = arguments
                .get("capability_id")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new(INVALID_PARAMS, "capability_id is required"))?
                .to_owned();
            let mut target = instance;
            let capability_version = match requested_version(&arguments)? {
                // D20: an omitted version is the newest the instance
                // registers, read from its own registry — never a table here.
                // The call then goes to the instance that answered, so the
                // version and the answer come from one registry. A refused
                // describe is the caller's answer, code and `retryable` as
                // given: guessing version 1 instead would, for `layout.*`,
                // apply the change and then report it unavailable.
                None => match described(link, target.as_ref()) {
                    Ok((answered_by, document)) => {
                        target = Some(answered_by);
                        newest_registered_version(&document, &capability_id)
                            .unwrap_or(FIRST_CAPABILITY_VERSION)
                    }
                    Err(refused) => return Ok(refused),
                },
                Some(version) => version,
            };
            let payload = arguments
                .get("payload")
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()));
            match link.invoke_with_idempotency_key(
                target.as_ref(),
                &capability_id,
                capability_version,
                payload,
                idempotency_key,
            ) {
                Ok(response) => Ok(result_of(response, Some(capability_version))),
                Err(error) => Ok(ToolResult::control_error(&error)),
            }
        }
        _ => Err(RpcError::new(
            INVALID_PARAMS,
            format!("unknown tool: {name}"),
        )),
    }
}

/// Remove the routing `instance_id` from the arguments, validating it as the
/// contract's instance identity. The gateway must never see it: the
/// capability payload is what the application registered, nothing more.
fn take_instance_id(arguments: &mut Map<String, Value>) -> Result<Option<InstanceId>, RpcError> {
    match arguments.remove(INSTANCE_ID_PROPERTY) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => InstanceId::new(raw).map(Some).map_err(|_| {
            RpcError::new(
                INVALID_PARAMS,
                "instance_id is not a Quantick instance identity; take it from quantick_describe",
            )
        }),
        Some(_) => Err(RpcError::new(INVALID_PARAMS, "instance_id is a string")),
    }
}

fn take_idempotency_key(
    arguments: &mut Map<String, Value>,
) -> Result<Option<IdempotencyKey>, RpcError> {
    match arguments.remove("idempotency_key") {
        None => Ok(None),
        Some(Value::String(key)) => IdempotencyKey::new(key).map(Some).map_err(|_| {
            RpcError::new(
                INVALID_PARAMS,
                "idempotency_key must be 1 to 128 printable ASCII bytes",
            )
        }),
        Some(_) => Err(RpcError::new(INVALID_PARAMS, "idempotency_key is a string")),
    }
}

fn forward(
    link: &mut dyn ControlLink,
    instance: Option<&InstanceId>,
    capability_id: &str,
    payload: Value,
) -> Result<ToolResult, RpcError> {
    match link.invoke(instance, capability_id, FIRST_CAPABILITY_VERSION, payload) {
        Ok(response) => Ok(result_of(response, None)),
        Err(error) => Ok(ToolResult::control_error(&error)),
    }
}

/// A capability response as a tool result: the result itself plus the
/// revisions that let a follow-up call reason about staleness.
/// `quantick_invoke` also names the version that answered, which its caller
/// may have left to the instance; the named tools declare an output schema
/// without that field and pass `None`.
fn result_of(
    response: quantick_control::wire::ResponseEnvelope,
    answered_version: Option<u32>,
) -> ToolResult {
    match response.outcome {
        ResponseOutcome::Success { result } => {
            let mut envelope = json!({
                "instance_id": response.instance_id,
                "capture_revision": response.capture_revision,
                "module_revisions": response.module_revisions,
                "warnings": response.warnings,
                "result": result,
            });
            if let (Some(version), Some(fields)) = (answered_version, envelope.as_object_mut()) {
                fields.insert("capability_version".to_owned(), json!(version));
            }
            ToolResult::structured(envelope)
        }
        ResponseOutcome::Failure { error } => ToolResult::control_error(&error),
    }
}

/// The explicit `capability_version` argument, `None` when omitted.
fn requested_version(arguments: &Map<String, Value>) -> Result<Option<u32>, RpcError> {
    arguments
        .get("capability_version")
        .map(|value| {
            value
                .as_u64()
                .and_then(|version| u32::try_from(version).ok())
                .filter(|version| *version >= 1)
                .ok_or_else(|| {
                    RpcError::new(INVALID_PARAMS, "capability_version is a positive integer")
                })
        })
        .transpose()
}

fn search(
    link: &mut dyn ControlLink,
    instance: Option<&InstanceId>,
    arguments: &Map<String, Value>,
) -> Result<ToolResult, RpcError> {
    if arguments.contains_key(LOOKUP_ID_PROPERTY) {
        return lookup(link, instance, arguments);
    }
    if arguments.contains_key("capability_version") {
        return Err(RpcError::new(
            INVALID_PARAMS,
            "capability_version needs capability_id",
        ));
    }
    let query = optional_string(arguments, "query")?.map(|query| query.to_lowercase());
    let module = optional_string(arguments, "module")?;
    let (instance_id, described) = match described(link, instance) {
        Ok(described) => described,
        Err(refused) => return Ok(refused),
    };
    let matches = |candidate: &Value, fields: &[&str]| -> bool {
        if let Some(module) = &module
            && candidate.get("module").and_then(Value::as_str) != Some(module.as_str())
            && candidate.get("module_id").and_then(Value::as_str) != Some(module.as_str())
        {
            return false;
        }
        match &query {
            None => true,
            Some(query) => fields.iter().any(|field| {
                candidate
                    .get(*field)
                    .and_then(Value::as_str)
                    .is_some_and(|text| text.to_lowercase().contains(query.as_str()))
            }),
        }
    };
    let capabilities = described
        .get("capabilities")
        .and_then(Value::as_array)
        .map(|capabilities| {
            capabilities
                .iter()
                .filter(|capability| matches(capability, &["id", "title", "description", "module"]))
                .map(|capability| {
                    // The description is matched, not repeated: the exact
                    // lookup by capability_id carries it.
                    Value::Object(picked(
                        capability,
                        &[
                            "id",
                            "version",
                            "title",
                            "module",
                            "effect",
                            "read_only",
                            "availability",
                            "required_permissions",
                            "pagination",
                        ],
                    ))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let snapshot_scopes = described
        .get("snapshot_scopes")
        .and_then(Value::as_array)
        .map(|scopes| {
            scopes
                .iter()
                .filter(|scope| matches(scope, &["id", "title", "description", "module_id"]))
                .map(|scope| {
                    // The describe document carries each scope's whole
                    // schema; the search names the scope and leaves the
                    // document to `quantick_invoke` on `control.describe`.
                    Value::Object(picked(
                        scope,
                        &[
                            "id",
                            "module_id",
                            "title",
                            "description",
                            "schema_version",
                            "required_permissions",
                        ],
                    ))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Ok(ToolResult::structured(json!({
        "instance_id": instance_id,
        "capability_count": capabilities.len(),
        "capabilities": capabilities,
        "snapshot_scope_count": snapshot_scopes.len(),
        "snapshot_scopes": snapshot_scopes,
    })))
}

/// The exact-ID mode of `quantick_search_capabilities`: one registry row, as
/// `control.describe` registers it, beside the connection's effective scopes.
/// The row keeps `availability` (runtime readiness) and
/// `required_permissions` (the static grant) as the registry states them;
/// nothing here folds them into one verdict, since the gateway may also
/// require permissions a payload names.
fn lookup(
    link: &mut dyn ControlLink,
    instance: Option<&InstanceId>,
    arguments: &Map<String, Value>,
) -> Result<ToolResult, RpcError> {
    if arguments.contains_key("query") || arguments.contains_key("module") {
        return Err(RpcError::new(
            INVALID_PARAMS,
            "capability_id is an exact lookup; omit query and module",
        ));
    }
    let capability_id = match arguments.get(LOOKUP_ID_PROPERTY) {
        Some(Value::String(id)) => id.as_str(),
        _ => {
            return Err(RpcError::new(INVALID_PARAMS, "capability_id is a string"));
        }
    };
    let version = requested_version(arguments)?;
    let (instance_id, described) = match described(link, instance) {
        Ok(described) => described,
        Err(refused) => return Ok(refused),
    };
    let selected = version.or_else(|| newest_registered_version(&described, capability_id));
    let row = selected.and_then(|version| {
        described
            .get(DESCRIBED_CAPABILITIES_KEY)
            .and_then(Value::as_array)?
            .iter()
            .find(|capability| {
                capability.get(CAPABILITY_ID_KEY).and_then(Value::as_str) == Some(capability_id)
                    && capability
                        .get(CAPABILITY_VERSION_KEY)
                        .and_then(Value::as_u64)
                        == Some(u64::from(version))
            })
    });
    let Some(capability) = row else {
        // The gateway's own refusal for an unregistered ID or version.
        let mut error = ControlError::new(
            static_id(ErrorCode::new(codes::CAPABILITY_UNKNOWN)),
            "capability ID or version is not registered",
            false,
        );
        error.context.next_steps = vec![
            "List registered IDs and versions with quantick_search_capabilities query or quantick_describe.".to_owned(),
        ];
        return Ok(ToolResult::control_error(&error));
    };
    Ok(ToolResult::structured(json!({
        "instance_id": instance_id,
        "effective_scopes": described.get("effective_scopes").cloned().unwrap_or(Value::Null),
        "capability": capability,
    })))
}

/// The instance's `control.describe` document and the instance that answered
/// it, or the tool result that says why there is none — the same control
/// error the caller's own call would have met.
fn described(
    link: &mut dyn ControlLink,
    instance: Option<&InstanceId>,
) -> Result<(InstanceId, Value), ToolResult> {
    let response = link
        .invoke(
            instance,
            DESCRIBE_CAPABILITY,
            FIRST_CAPABILITY_VERSION,
            json!({}),
        )
        .map_err(|error| ToolResult::control_error(&error))?;
    match response.outcome {
        ResponseOutcome::Success { result } => Ok((response.instance_id, result)),
        ResponseOutcome::Failure { error } => Err(ToolResult::control_error(&error)),
    }
}

/// What `quantick_describe` answers for one instance: an index of its
/// `control.describe` document, read before every task, so it carries IDs and
/// state and none of the per-capability prose or schemas — those cost a model
/// context on every describe and are one `capability_id` lookup away. The full
/// document stays reachable unchanged through `quantick_invoke`.
fn describe_index(document: &Value) -> Value {
    let rows = |key: &str| {
        document
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let mut index = picked(
        document,
        &[
            "application_version",
            "application_commit",
            "protocol_version",
            "effective_profile",
            "effective_scopes",
            "effective_limits",
        ],
    );
    let module_ids = rows("modules").filter_map(|module| module.get("id").cloned());
    index.insert("module_ids".to_owned(), module_ids.collect());
    let capabilities = rows(DESCRIBED_CAPABILITIES_KEY).map(|capability| {
        let mut row = picked(capability, &["id", "version", "title", "effect"]);
        if let Some(availability) = capability.get("availability")
            && availability.get("status").and_then(Value::as_str) != Some("available")
        {
            row.insert("availability".to_owned(), availability.clone());
        }
        Value::Object(row)
    });
    index.insert("capabilities".to_owned(), capabilities.collect());
    let scopes = rows("snapshot_scopes")
        .map(|scope| Value::Object(picked(scope, &["id", "title", "required_permissions"])));
    index.insert("snapshot_scopes".to_owned(), scopes.collect());
    Value::Object(index)
}

/// The named fields `source` carries, in that order; absent ones are skipped.
fn picked(source: &Value, fields: &[&str]) -> Map<String, Value> {
    fields
        .iter()
        .filter_map(|field| Some(((*field).to_owned(), source.get(*field)?.clone())))
        .collect()
}

/// The describe document's keys the version resolution reads. Named once so
/// a test can hold them to the committed describe contract: a renamed key
/// would otherwise leave every version-less call quietly on version 1.
const DESCRIBED_CAPABILITIES_KEY: &str = "capabilities";
const CAPABILITY_ID_KEY: &str = "id";
const CAPABILITY_VERSION_KEY: &str = "version";

/// The highest version a describe document registers for `capability_id`.
/// The registry lists one row per version, so a capability that kept v1 when
/// v2 arrived appears twice. `None` when the ID is not listed at all.
fn newest_registered_version(described: &Value, capability_id: &str) -> Option<u32> {
    described
        .get(DESCRIBED_CAPABILITIES_KEY)
        .and_then(Value::as_array)?
        .iter()
        .filter(|capability| {
            capability.get(CAPABILITY_ID_KEY).and_then(Value::as_str) == Some(capability_id)
        })
        .filter_map(|capability| {
            capability
                .get(CAPABILITY_VERSION_KEY)
                .and_then(Value::as_u64)
        })
        .filter_map(|version| u32::try_from(version).ok())
        .max()
}

fn optional_string(arguments: &Map<String, Value>, key: &str) -> Result<Option<String>, RpcError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if text.chars().count() <= SEARCH_QUERY_MAX_CHARS => {
            Ok(Some(text.clone()))
        }
        Some(Value::String(_)) => Err(RpcError::new(
            INVALID_PARAMS,
            format!("{key} is at most {SEARCH_QUERY_MAX_CHARS} characters"),
        )),
        Some(_) => Err(RpcError::new(INVALID_PARAMS, format!("{key} is a string"))),
    }
}

fn internal(error: serde_json::Error) -> RpcError {
    RpcError::new(
        crate::jsonrpc::INTERNAL_ERROR,
        format!("result serialization failed: {error}"),
    )
}

#[allow(
    clippy::expect_used,
    reason = "the documents are committed and a test parses every one"
)]
fn parse_schema(document: &str) -> Value {
    serde_json::from_str(document).expect("committed contract documents are valid JSON")
}

fn instance_id_schema() -> Value {
    json!({
        "type": "string",
        "description": "Routing only, removed before the instance sees the call: which running instance answers. Omit it when exactly one instance is live; take it from quantick_describe otherwise."
    })
}

fn instance_only_schema() -> Value {
    json!({
        "type": "object",
        "properties": { INSTANCE_ID_PROPERTY: instance_id_schema() },
        "additionalProperties": false
    })
}

/// Add the routing property to a committed capability input schema. The
/// committed document forbids unknown properties, so the routing one has to
/// be declared here and stripped again before the payload is forwarded.
/// Take one required routing choice out of the arguments, so the payload the
/// instance validates is exactly its own committed input document.
fn take_choice(arguments: &mut Map<String, Value>, property: &str) -> Result<String, RpcError> {
    match arguments.remove(property) {
        Some(Value::String(choice)) => Ok(choice),
        Some(_) => Err(RpcError::new(
            INVALID_PARAMS,
            format!("{property} must be a string"),
        )),
        None => Err(RpcError::new(
            INVALID_PARAMS,
            format!("{property} is required"),
        )),
    }
}

fn with_instance_routing(mut schema: Value) -> Value {
    if let Some(object) = schema.as_object_mut() {
        object.remove("$schema");
        let properties = object
            .entry("properties")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(properties) = properties.as_object_mut() {
            properties.insert(INSTANCE_ID_PROPERTY.to_owned(), instance_id_schema());
        }
    }
    schema
}

fn search_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            INSTANCE_ID_PROPERTY: instance_id_schema(),
            "query": {
                "type": "string",
                "maxLength": SEARCH_QUERY_MAX_CHARS,
                "description": "Case-insensitive substring matched against capability and scope IDs, titles, descriptions and modules. Omit to list everything."
            },
            "module": {
                "type": "string",
                "maxLength": SEARCH_QUERY_MAX_CHARS,
                "description": "Restrict to one owning module ID, such as chart or health."
            },
            LOOKUP_ID_PROPERTY: {
                "type": "string",
                "description": "Exact lookup; not with query or module."
            },
            "capability_version": {
                "type": "integer",
                "minimum": 1,
                "description": "Omitted: newest."
            }
        },
        "additionalProperties": false
    })
}

fn invoke_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            INSTANCE_ID_PROPERTY: instance_id_schema(),
            "capability_id": {
                "type": "string",
                "pattern": "^[a-z][a-z0-9_]*(\\.[a-z][a-z0-9_]*){1,7}$",
                "description": "A registered capability ID from quantick_describe or quantick_search_capabilities."
            },
            "capability_version": {
                "type": "integer",
                "minimum": 1,
                "description": "Which registered version to call. Omitted: the newest version the instance registers for capability_id, as quantick_describe lists them. An ID the instance does not register is refused as unknown either way."
            },
            "idempotency_key": {
                "type": "string", "minLength": 1, "maxLength": CONTROL_IDEMPOTENCY_KEY_MAX_BYTES,
                "pattern": "^[ -~]+$",
                "description": "Optional key passed unchanged to the instance when the capability permits it. Identical input deduplicates on the same connection while retained; bounded records can expire or be evicted. A missing mutation result requires readback even with a key, never a retry on a new connection."
            },
            "payload": {
                "type": "object",
                "description": "The capability's declared input, validated by the instance against the schema quantick_describe publishes."
            }
        },
        "required": ["capability_id"],
        "additionalProperties": false
    })
}

/// The `quantick_describe` output: either the instance list (no ID given) or
/// the instance's [`describe_index`], whose identifiers and states keep the
/// contract's definitions.
fn describe_output_schema() -> Value {
    let mut definitions = definitions_of(&parse_schema(DESCRIBE_RESULT_SCHEMA));
    definitions.insert(
        "InstanceList".to_owned(),
        json!({
            "type": "object",
            "properties": {
                "instances": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "instance_id": { "type": "string" },
                            "application_version": { "type": "string" },
                            "application_commit": { "type": "string" },
                            "process_id": { "type": "integer", "minimum": 0 },
                            "published_at_unix_ms": { "type": "integer" }
                        },
                        "required": ["instance_id", "application_version", "application_commit", "process_id", "published_at_unix_ms"]
                    }
                },
                "issues": { "type": "array", "items": { "type": "string" } },
                "next_steps": { "type": "array", "items": { "type": "string" } }
            },
            "required": ["instances", "issues", "next_steps"]
        }),
    );
    let id_list = |definition: &str| json!({ "type": "array", "items": { "$ref": format!("#/$defs/{definition}") } });
    definitions.insert(
        "DescribeIndex".to_owned(),
        json!({
            "type": "object",
            "properties": {
                "application_version": { "type": "string" },
                "application_commit": { "type": "string" },
                "protocol_version": { "type": "integer", "minimum": 0 },
                "effective_profile": { "$ref": "#/$defs/ProfileId" },
                "effective_scopes": id_list("PermissionId"),
                "effective_limits": { "$ref": "#/$defs/ProtocolLimits" },
                "module_ids": id_list("ModuleId"),
                "capabilities": { "type": "array", "items": {
                    "type": "object",
                    "properties": {
                        "id": { "$ref": "#/$defs/CapabilityId" },
                        "version": { "type": "integer", "minimum": 1 },
                        "title": { "type": "string" },
                        "effect": { "$ref": "#/$defs/EffectId" },
                        "availability": { "$ref": "#/$defs/Availability", "description": "Present only when the capability is not available." }
                    },
                    "required": ["id", "version", "title", "effect"],
                    "additionalProperties": false
                } },
                "snapshot_scopes": { "type": "array", "items": {
                    "type": "object",
                    "properties": {
                        "id": { "$ref": "#/$defs/SnapshotScopeId" },
                        "title": { "type": "string" },
                        "required_permissions": id_list("PermissionId")
                    },
                    "required": ["id", "title", "required_permissions"],
                    "additionalProperties": false
                } }
            },
            "required": ["application_version", "application_commit", "protocol_version", "effective_profile", "effective_scopes", "effective_limits", "module_ids", "capabilities", "snapshot_scopes"],
            "additionalProperties": false
        }),
    );
    // The capability response wraps the index like every other forwarded
    // capability result does; the error branch is the same.
    definitions.insert(
        "CapabilityResponse".to_owned(),
        response_wrapper_schema(json!({ "$ref": "#/$defs/DescribeIndex" })),
    );
    add_error_branch(&mut definitions);
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$defs": definitions,
        "oneOf": [
            { "$ref": "#/$defs/InstanceList" },
            { "$ref": "#/$defs/CapabilityResponse" },
            { "$ref": "#/$defs/ErrorResponse" }
        ]
    })
}

/// The output schema of a forwarded capability: the envelope fields the
/// adapter returns around the capability's own result document.
fn capability_output_schema(capability_result: Value) -> Value {
    let mut definitions = definitions_of(&capability_result);
    let mut result = capability_result;
    if let Some(object) = result.as_object_mut() {
        object.remove("$defs");
        object.remove("$schema");
    }
    definitions.insert("CapabilityResult".to_owned(), result);
    definitions.insert(
        "CapabilityResponse".to_owned(),
        response_wrapper_schema(json!({ "$ref": "#/$defs/CapabilityResult" })),
    );
    add_error_branch(&mut definitions);
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$defs": definitions,
        "oneOf": [
            { "$ref": "#/$defs/CapabilityResponse" },
            { "$ref": "#/$defs/ErrorResponse" }
        ]
    })
}

/// The error branch of every output schema: `{ "error": <control error> }`,
/// the shape [`ToolResult::control_error`] produces. The control error's own
/// definitions are hoisted beside the capability's; the names do not collide
/// because both come from the same contract generator.
fn add_error_branch(definitions: &mut BTreeMap<String, Value>) {
    let error = parse_schema(CONTROL_ERROR_SCHEMA);
    for (name, schema) in definitions_of(&error) {
        definitions.entry(name).or_insert(schema);
    }
    let mut error_body = error;
    if let Some(object) = error_body.as_object_mut() {
        object.remove("$defs");
        object.remove("$schema");
    }
    definitions.insert("ControlError".to_owned(), error_body);
    definitions.insert(
        "ErrorResponse".to_owned(),
        json!({
            "type": "object",
            "properties": { "error": { "$ref": "#/$defs/ControlError" } },
            "required": ["error"],
            "additionalProperties": false
        }),
    );
}

fn response_wrapper_schema(result: Value) -> Value {
    json!({
        "type": "object",
        "properties": {
            "instance_id": { "type": "string" },
            "capture_revision": { "type": ["string", "null"], "description": "Present for a coherent captured read; a decimal string." },
            "module_revisions": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "module_id": { "type": "string" },
                        "revision": { "type": "string" }
                    },
                    "required": ["module_id", "revision"]
                }
            },
            "warnings": { "type": "array" },
            "result": result
        },
        "required": ["instance_id", "module_revisions", "warnings", "result"]
    })
}

/// The `$defs` of a committed document, hoisted so `#/$defs/...` references
/// keep resolving when the document is nested under a wrapper. JSON Schema
/// references resolve against the root document, never the subschema.
fn definitions_of(document: &Value) -> BTreeMap<String, Value> {
    document
        .get("$defs")
        .and_then(Value::as_object)
        .map(|definitions| {
            definitions
                .iter()
                .map(|(name, schema)| (name.clone(), schema.clone()))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use quantick_control::{error::ControlError, schema::validate_schema};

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
                validate_schema(output).unwrap_or_else(|error| {
                    panic!("{} output schema is invalid: {error}", tool.name)
                });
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
                    quantick_control::id::ErrorCode::new(
                        quantick_control::error::codes::BACKPRESSURE,
                    )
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
}

#[cfg(test)]
mod cockpit_ceiling_tests {
    use super::*;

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
}
