//! Versioned transport-neutral request, response, and actor envelopes.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::Value;

use crate::{
    canonical::validate_control_value,
    error::ControlError,
    id::{
        CapabilityId, ConnectionId, ErrorCode, IdempotencyKey, InstanceId, PrincipalId, RequestId,
    },
    limits::{CONTROL_CLIENT_NAME_MAX_BYTES, CONTROL_REASON_MAX_BYTES},
    wire::{ModuleRevision, WireU64},
};

/// Field names a client may never supply on a request: the actor context is
/// assigned by the gateway after authentication, never accepted from the wire.
/// The codec refuses a request carrying any of them, and the published schema
/// forbids the same names (see [`reject_reserved_actor_fields`]), so a client
/// generated from the contract cannot build a request the host will refuse.
pub const RESERVED_ACTOR_FIELDS: &[&str] = &[
    "actor",
    "actor_context",
    "actor_kind",
    "client_name",
    "connection_id",
    "principal_id",
    "requested_at_unix_ms",
];

/// Make the generated request schema refuse exactly what the codec refuses.
///
/// Denying every unknown field would be the shorter spelling, and it was the
/// first one tried. The contract rules it out: reserved actor fields are
/// rejected, and *other* additive fields follow the compatibility rule, so a
/// host must stay a tolerant reader of an envelope a newer client may extend.
/// A `not`/`anyOf`/`required` clause forbids the reserved names alone and
/// leaves the envelope open to additive evolution.
fn reject_reserved_actor_fields(schema: &mut schemars::Schema) {
    let forbidden = RESERVED_ACTOR_FIELDS
        .iter()
        .map(|field| serde_json::json!({ "required": [field] }))
        .collect::<Vec<_>>();
    schema.insert("not".to_owned(), serde_json::json!({ "anyOf": forbidden }));
}

/// A request as it arrives from a client.
///
/// Unknown fields other than the reserved actor names are ignored, as the
/// contract's tolerant-reader rule requires of every wire DTO.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(transform = reject_reserved_actor_fields)]
pub struct RequestEnvelope {
    #[schemars(range(min = 1))]
    pub protocol_version: u32,
    pub request_id: RequestId,
    pub instance_id: InstanceId,
    pub capability_id: CapabilityId,
    #[schemars(range(min = 1))]
    pub capability_version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected_revisions: Vec<ModuleRevision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<IdempotencyKey>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub dry_run: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = CONTROL_REASON_MAX_BYTES))]
    pub reason: Option<String>,
    /// Capability input. Floating-point numbers are rejected: exact decimals
    /// cross this boundary as strings, so a price never arrives as an f64.
    /// JSON Schema cannot express that over arbitrary nesting, so the schema
    /// states it and `canonical::validate_control_value` enforces it.
    pub payload: Value,
}

const fn is_false(value: &bool) -> bool {
    !*value
}

impl RequestEnvelope {
    pub fn validate(&self) -> Result<(), ControlError> {
        if self.protocol_version == 0 || self.capability_version == 0 {
            return Err(ControlError::invalid_request(
                "protocol and capability versions must be positive",
            ));
        }
        if self
            .reason
            .as_ref()
            .is_some_and(|reason| reason.len() > CONTROL_REASON_MAX_BYTES)
        {
            return Err(ControlError::invalid_request(
                "reason exceeds its byte limit",
            ));
        }
        validate_revisions(&self.expected_revisions)?;
        validate_control_json("request payload", &self.payload)
    }
}

fn validate_revisions(revisions: &[ModuleRevision]) -> Result<(), ControlError> {
    let mut modules = BTreeSet::new();
    for revision in revisions {
        if !modules.insert(&revision.module_id) {
            return Err(ControlError::invalid_request(
                "module revision list contains a duplicate module",
            ));
        }
    }
    Ok(())
}

fn validate_sorted_revisions(revisions: &[ModuleRevision]) -> Result<(), ControlError> {
    validate_revisions(revisions)?;
    if revisions
        .windows(2)
        .any(|pair| pair[0].module_id > pair[1].module_id)
    {
        return Err(ControlError::invalid_request(
            "response module revisions are not deterministically sorted",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ResponseOutcome {
    Success { result: Value },
    Failure { error: ControlError },
}

impl<'de> Deserialize<'de> for ResponseOutcome {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let mut object = serde_json::Map::<String, Value>::deserialize(deserializer)?;
        let result = object.remove("result");
        let error = object.remove("error");
        match (result, error) {
            (Some(result), None) => Ok(Self::Success { result }),
            (None, Some(error)) => serde_json::from_value(error)
                .map(|error| Self::Failure { error })
                .map_err(de::Error::custom),
            (Some(_), Some(_)) => Err(de::Error::custom(
                "response must contain exactly one of result or error",
            )),
            (None, None) => Err(de::Error::custom(
                "response must contain either result or error",
            )),
        }
    }
}

impl JsonSchema for ResponseOutcome {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ResponseOutcome".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let error_schema = generator.subschema_for::<ControlError>();
        schemars::json_schema!({
            "properties": {
                "result": true,
                "error": error_schema
            },
            "oneOf": [
                {
                    "required": ["result"],
                    "not": {"required": ["error"]}
                },
                {
                    "required": ["error"],
                    "not": {"required": ["result"]}
                }
            ]
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResponseEnvelope {
    #[schemars(range(min = 1))]
    pub protocol_version: u32,
    pub request_id: RequestId,
    pub instance_id: InstanceId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_revision: Option<WireU64>,
    pub module_revisions: Vec<ModuleRevision>,
    #[serde(flatten)]
    pub outcome: ResponseOutcome,
    pub warnings: Vec<ControlWarning>,
}

impl ResponseEnvelope {
    pub fn validate(&self) -> Result<(), ControlError> {
        if self.protocol_version == 0 {
            return Err(ControlError::invalid_request(
                "protocol version must be positive",
            ));
        }
        validate_sorted_revisions(&self.module_revisions)?;
        match &self.outcome {
            ResponseOutcome::Success { result } => validate_control_json("response result", result),
            ResponseOutcome::Failure { error } => {
                validate_sorted_revisions(&error.context.current_revisions)?;
                if let Some(details) = &error.context.details {
                    validate_control_json("error details", details)?;
                }
                Ok(())
            }
        }
    }

    pub fn validate_for(&self, request: &RequestEnvelope) -> Result<(), ControlError> {
        self.validate()?;
        if self.protocol_version != request.protocol_version
            || self.request_id != request.request_id
            || self.instance_id != request.instance_id
        {
            return Err(ControlError::invalid_request(
                "response does not correlate with its request",
            ));
        }
        Ok(())
    }
}

fn validate_control_json(kind: &str, value: &Value) -> Result<(), ControlError> {
    validate_control_value(value).map_err(|error| {
        ControlError::invalid_request(format!("{kind} is not valid control JSON: {error}"))
    })
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ControlWarning {
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    HumanUi,
    Automation,
    Agent,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ActorContext {
    pub actor_kind: ActorKind,
    pub principal_id: PrincipalId,
    #[schemars(
        length(min = 1, max = CONTROL_CLIENT_NAME_MAX_BYTES),
        regex(pattern = r"^[^\x00-\x1f\x7f]+$")
    )]
    pub client_name: String,
    pub connection_id: ConnectionId,
    pub request_id: RequestId,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = CONTROL_REASON_MAX_BYTES))]
    pub reason: Option<String>,
    pub requested_at_unix_ms: i64,
}

impl ActorContext {
    pub fn validate(&self) -> Result<(), ControlError> {
        if self.client_name.trim().is_empty()
            || self.client_name.len() > CONTROL_CLIENT_NAME_MAX_BYTES
            || self.client_name.chars().any(char::is_control)
        {
            return Err(ControlError::invalid_request(
                "actor client name is invalid",
            ));
        }
        if self
            .reason
            .as_ref()
            .is_some_and(|reason| reason.len() > CONTROL_REASON_MAX_BYTES)
        {
            return Err(ControlError::invalid_request(
                "actor reason exceeds its byte limit",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AuthorizedRequest {
    pub envelope: RequestEnvelope,
    pub actor: ActorContext,
}

impl AuthorizedRequest {
    pub fn validate(&self) -> Result<(), ControlError> {
        self.envelope.validate()?;
        self.actor.validate()?;
        if self.actor.request_id != self.envelope.request_id
            || self.actor.reason != self.envelope.reason
        {
            return Err(ControlError::invalid_request(
                "trusted actor context does not match its request",
            ));
        }
        Ok(())
    }
}
