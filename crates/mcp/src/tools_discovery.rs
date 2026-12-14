//! Discovery: capability search, lookup and the describe index, with version resolution.

use quantick_control::error::{ControlError, codes};
use quantick_control::id::{ErrorCode, InstanceId, static_id};
use quantick_control::wire::ResponseOutcome;
use serde_json::{Map, Value, json};

use super::{
    DESCRIBE_CAPABILITY, FIRST_CAPABILITY_VERSION, LOOKUP_ID_PROPERTY, optional_string,
    requested_version,
};
use crate::{
    jsonrpc::{INVALID_PARAMS, RpcError},
    link::ControlLink,
    protocol::ToolResult,
};

pub(super) fn search(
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
pub(super) fn described(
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
pub(super) fn describe_index(document: &Value) -> Value {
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
pub(super) const DESCRIBED_CAPABILITIES_KEY: &str = "capabilities";
pub(super) const CAPABILITY_ID_KEY: &str = "id";
pub(super) const CAPABILITY_VERSION_KEY: &str = "version";

/// The highest version a describe document registers for `capability_id`.
/// The registry lists one row per version, so a capability that kept v1 when
/// v2 arrived appears twice. `None` when the ID is not listed at all.
pub(super) fn newest_registered_version(described: &Value, capability_id: &str) -> Option<u32> {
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
