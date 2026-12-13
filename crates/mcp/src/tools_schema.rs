//! Tool schemas: committed contract documents wrapped with routing, response and error branches.

use std::collections::BTreeMap;

use quantick_control::limits::CONTROL_IDEMPOTENCY_KEY_MAX_BYTES;
use serde_json::{Map, Value, json};

use super::{
    CONTROL_ERROR_SCHEMA, DESCRIBE_RESULT_SCHEMA, INSTANCE_ID_PROPERTY, LOOKUP_ID_PROPERTY,
    SEARCH_QUERY_MAX_CHARS,
};

#[allow(
    clippy::expect_used,
    reason = "the documents are committed and a test parses every one"
)]
pub(super) fn parse_schema(document: &str) -> Value {
    serde_json::from_str(document).expect("committed contract documents are valid JSON")
}

fn instance_id_schema() -> Value {
    json!({
        "type": "string",
        "description": "Routing only, removed before the instance sees the call: which running instance answers. Omit it when exactly one instance is live; take it from quantick_describe otherwise."
    })
}

pub(super) fn instance_only_schema() -> Value {
    json!({
        "type": "object",
        "properties": { INSTANCE_ID_PROPERTY: instance_id_schema() },
        "additionalProperties": false
    })
}

/// Add the routing property to a committed capability input schema. The
/// committed document forbids unknown properties, so the routing one has to
/// be declared here and stripped again before the payload is forwarded.
pub(super) fn with_instance_routing(mut schema: Value) -> Value {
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

pub(super) fn search_schema() -> Value {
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

pub(super) fn invoke_schema() -> Value {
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
pub(super) fn describe_output_schema() -> Value {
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
pub(super) fn capability_output_schema(capability_result: Value) -> Value {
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
