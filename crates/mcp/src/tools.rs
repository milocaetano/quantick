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

use quantick_control::envelope::ResponseOutcome;
use quantick_control::id::{IdempotencyKey, InstanceId};
use serde_json::{Map, Value, json};

use crate::{
    jsonrpc::{INVALID_PARAMS, RpcError},
    link::ControlLink,
    protocol::ToolResult,
};

#[path = "tools_discovery.rs"]
mod discovery;
#[path = "tools_list.rs"]
mod list;
#[path = "tools_schema.rs"]
mod schema;

use discovery::{describe_index, described, newest_registered_version, search};
pub use list::{tools, tools_with_recovery, tools_with_sensitive_edits};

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
    response: quantick_control::envelope::ResponseEnvelope,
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

#[allow(
    clippy::expect_used,
    reason = "the documents are committed and a test parses every one"
)]
fn parse_schema(document: &str) -> Value {
    serde_json::from_str(document).expect("committed contract documents are valid JSON")
}

#[cfg(test)]
#[path = "tools_inline_tests.rs"]
mod tools_inline_tests;

#[cfg(test)]
#[path = "cockpit_ceiling_tests.rs"]
mod cockpit_ceiling_tests;
