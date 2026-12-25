//! JSON Schema validation, generation, and conservative compatibility checks.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use schemars::JsonSchema;
use serde_json::Value;

const DRAFT_2020_12_SCHEMA_URI: &str = "https://json-schema.org/draft/2020-12/schema";

#[allow(
    clippy::expect_used,
    reason = "a derived JSON Schema is plain data and always serializes"
)]
pub fn generated_schema<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).expect("generated JSON Schema is serializable")
}

/// A published document: its file name under `schemas/control` and the
/// schema `T` generates.
#[must_use]
pub fn schema_document<T: JsonSchema>(file_name: &'static str) -> (&'static str, Value) {
    (file_name, generated_schema::<T>())
}

pub fn validate_schema(schema: &Value) -> Result<(), SchemaError> {
    CompiledSchema::new(schema).map(|_| ())
}

pub struct CompiledSchema {
    validator: Arc<jsonschema::Validator>,
}

/// Distinct schemas one process keeps compiled. The built-in registries hold
/// a few hundred; the cap only stops a caller minting schemas from growing it.
const SHARED_SCHEMA_CAPACITY: usize = 4_096;

impl CompiledSchema {
    /// Admission is a pure function of the schema, so a schema that passed
    /// once shares its validator: every registry a process builds (each test
    /// app re-registers the built-in capabilities) compiles each schema once.
    /// A refused schema is never kept, and is checked afresh every time.
    pub fn new(schema: &Value) -> Result<Self, SchemaError> {
        type Shared = Mutex<BTreeMap<String, Arc<jsonschema::Validator>>>;
        static SHARED: OnceLock<Shared> = OnceLock::new();
        let shared = SHARED.get_or_init(Shared::default);
        let key = schema.to_string();
        let held = shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned();
        if let Some(validator) = held {
            return Ok(Self { validator });
        }
        let validator = Arc::new(Self::admit(schema)?);
        let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
        if shared.len() < SHARED_SCHEMA_CAPACITY {
            shared.insert(key, Arc::clone(&validator));
        }
        Ok(Self { validator })
    }

    fn admit(schema: &Value) -> Result<jsonschema::Validator, SchemaError> {
        if let Some(dialect) = schema
            .as_object()
            .and_then(|object| object.get("$schema"))
            .and_then(Value::as_str)
            && dialect != DRAFT_2020_12_SCHEMA_URI
        {
            return Err(SchemaError::UnsupportedDialect(dialect.to_owned()));
        }
        reject_external_references(schema)?;
        jsonschema::draft202012::meta::validate(schema)
            .map_err(|error| SchemaError::InvalidSchema(error.masked().to_string()))?;
        compile(schema)
    }

    pub fn validate(&self, instance: &Value) -> Result<(), SchemaError> {
        self.validator.validate(instance).map_err(|error| {
            SchemaError::InvalidInstance(format!(
                "instance at {} does not satisfy schema keyword {}",
                error.instance_path(),
                error.kind().keyword()
            ))
        })
    }
}

/// Compile one schema with the options every control-plane validator uses.
///
/// Patterns run under the linear-time `regex` engine only. Left to its default,
/// `jsonschema` hands lookaround and backreferences to a backtracking engine and
/// then runs them against attacker-supplied payloads; a module registering a
/// capability chooses its patterns, and the host pays for them. Selecting the
/// linear engine here makes `build` refuse such a pattern at the door — on the
/// pattern the validator actually runs, after the crate's own ECMA-to-Rust
/// translation — so the guard cannot drift from the engine, and a plain regex
/// syntax error is reported as the invalid schema it is.
///
/// [`CompiledSchema::new`] is the only caller, which is what keeps the guard
/// and the engine from drifting apart: there is one door, and it is this one.
fn compile(schema: &Value) -> Result<jsonschema::Validator, SchemaError> {
    jsonschema::draft202012::options()
        .with_pattern_options(jsonschema::PatternOptions::regex())
        .build(schema)
        .map_err(|error| SchemaError::InvalidSchema(error.masked().to_string()))
}

/// Check one instance against a schema, compiling the schema for this call
/// alone.
///
/// This is the one-shot door, for registration-time example checks and tests.
/// A caller validating the *same* schema repeatedly — every request against a
/// registered capability — holds a [`CompiledSchema`] instead and pays the
/// meta-validation and compilation once, at registration, rather than on every
/// request.
pub fn validate_instance(schema: &Value, instance: &Value) -> Result<(), SchemaError> {
    CompiledSchema::new(schema)?.validate(instance)
}

fn reject_external_references(value: &Value) -> Result<(), SchemaError> {
    match value {
        Value::Array(values) => {
            for value in values {
                reject_external_references(value)?;
            }
        }
        Value::Object(values) => {
            for keyword in ["$ref", "$dynamicRef"] {
                if let Some(reference) = values.get(keyword).and_then(Value::as_str)
                    && !reference.starts_with('#')
                {
                    return Err(SchemaError::ExternalReference(reference.to_owned()));
                }
            }
            for value in values.values() {
                reject_external_references(value)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Compatibility {
    Additive,
    Breaking(Vec<String>),
}

impl Compatibility {
    pub fn is_breaking(&self) -> bool {
        matches!(self, Self::Breaking(_))
    }
}

/// Which way a schema's documents travel, which decides whether gaining a
/// variant is additive: a server that accepts one more input variant still
/// accepts every old request, but a client reading an output may meet a
/// variant it cannot decode, and the contract promises tolerance only for
/// unknown fields (`docs/control-plane/control-contract.md` section 3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchemaDirection {
    /// Client to server: a request, query or capability input.
    Input,
    /// Server to client, or both ways: results, events, cursors, errors.
    Output,
}

impl SchemaDirection {
    /// The direction a published file's name declares. A name that does not
    /// say it is an input is compared as an output, the stricter reading.
    #[must_use]
    pub fn of_file_name(file_name: &str) -> Self {
        let input = ["-input-v", "-request-v", "-query-v"]
            .iter()
            .any(|marker| file_name.contains(marker))
            || file_name.starts_with("request-envelope-v");
        if input { Self::Input } else { Self::Output }
    }
}

pub fn compare_schemas(
    direction: SchemaDirection,
    previous: &Value,
    next: &Value,
) -> Compatibility {
    let mut reasons = Vec::new();
    compare_at(direction, previous, next, "$", &mut reasons);
    if reasons.is_empty() {
        Compatibility::Additive
    } else {
        reasons.sort();
        reasons.dedup();
        Compatibility::Breaking(reasons)
    }
}

pub fn require_compatible_version(
    direction: SchemaDirection,
    previous_version: u32,
    previous_schema: &Value,
    next_version: u32,
    next_schema: &Value,
) -> Result<Compatibility, SchemaError> {
    if previous_version == 0 || next_version == 0 || next_version < previous_version {
        return Err(SchemaError::InvalidVersion);
    }
    validate_schema(previous_schema)?;
    validate_schema(next_schema)?;
    let compatibility = compare_schemas(direction, previous_schema, next_schema);
    if next_version == previous_version
        && let Compatibility::Breaking(reasons) = &compatibility
    {
        return Err(SchemaError::BreakingChangeWithoutVersionBump(
            reasons.clone(),
        ));
    }
    Ok(compatibility)
}

fn compare_at(
    direction: SchemaDirection,
    previous: &Value,
    next: &Value,
    path: &str,
    reasons: &mut Vec<String>,
) {
    let (Some(previous), Some(next)) = (previous.as_object(), next.as_object()) else {
        if previous != next {
            reasons.push(format!("{path}: boolean or non-object schema changed"));
        }
        return;
    };

    compare_type(previous.get("type"), next.get("type"), path, reasons);
    compare_enum(
        direction,
        previous.get("enum"),
        next.get("enum"),
        path,
        reasons,
    );
    compare_restriction_keyword(previous, next, "const", path, reasons);
    compare_restriction_keyword(previous, next, "pattern", path, reasons);
    compare_restriction_keyword(previous, next, "format", path, reasons);
    compare_restriction_keyword(previous, next, "contentEncoding", path, reasons);
    compare_restriction_keyword(previous, next, "contentMediaType", path, reasons);
    compare_restriction_keyword(previous, next, "multipleOf", path, reasons);
    compare_semantic_keyword(previous, next, "x-unit", path, reasons);
    compare_lower_bound(previous, next, "minimum", path, reasons);
    compare_lower_bound(previous, next, "exclusiveMinimum", path, reasons);
    compare_lower_bound(previous, next, "minLength", path, reasons);
    compare_lower_bound(previous, next, "minItems", path, reasons);
    compare_lower_bound(previous, next, "minProperties", path, reasons);
    compare_lower_bound(previous, next, "minContains", path, reasons);
    compare_upper_bound(previous, next, "maximum", path, reasons);
    compare_upper_bound(previous, next, "exclusiveMaximum", path, reasons);
    compare_upper_bound(previous, next, "maxLength", path, reasons);
    compare_upper_bound(previous, next, "maxItems", path, reasons);
    compare_upper_bound(previous, next, "maxProperties", path, reasons);
    compare_upper_bound(previous, next, "maxContains", path, reasons);

    compare_variants(direction, previous, next, "oneOf", path, reasons);
    compare_variants(direction, previous, next, "anyOf", path, reasons);
    for keyword in [
        "allOf",
        "not",
        "$ref",
        "$dynamicRef",
        "if",
        "then",
        "else",
        "propertyNames",
        "patternProperties",
        "dependentRequired",
        "dependentSchemas",
        "unevaluatedProperties",
        "unevaluatedItems",
        "prefixItems",
    ] {
        compare_restriction_keyword(previous, next, keyword, path, reasons);
    }
    compare_false_to_true_keyword(previous, next, "uniqueItems", path, reasons);
    for keyword in ["$id", "$anchor", "$dynamicAnchor"] {
        compare_semantic_keyword(previous, next, keyword, path, reasons);
    }

    let previous_required = string_set(previous.get("required"));
    let next_required = string_set(next.get("required"));
    for required in next_required.difference(&previous_required) {
        reasons.push(format!(
            "{path}: optional property `{required}` became required"
        ));
    }

    let previous_properties = previous.get("properties").and_then(Value::as_object);
    let next_properties = next.get("properties").and_then(Value::as_object);
    if let Some(previous_properties) = previous_properties {
        for (name, previous_property) in previous_properties {
            let property_path = format!("{path}/properties/{name}");
            match next_properties.and_then(|properties| properties.get(name)) {
                Some(next_property) => compare_at(
                    direction,
                    previous_property,
                    next_property,
                    &property_path,
                    reasons,
                ),
                None => reasons.push(format!("{property_path}: property was removed")),
            }
        }
    }

    compare_subschema_keyword(direction, previous, next, "items", path, reasons);
    compare_subschema_keyword(direction, previous, next, "contains", path, reasons);
    compare_named_subschemas(direction, previous, next, "$defs", path, reasons);
    compare_named_subschemas(direction, previous, next, "definitions", path, reasons);
    compare_additional_properties(direction, previous, next, path, reasons);
}

fn compare_type(
    previous: Option<&Value>,
    next: Option<&Value>,
    path: &str,
    reasons: &mut Vec<String>,
) {
    match (previous, next) {
        (None, Some(_)) => reasons.push(format!("{path}: accepted JSON types were narrowed")),
        (Some(_), None) | (None, None) => {}
        (Some(previous), Some(next)) => {
            let previous = type_set(previous);
            let next = type_set(next);
            if !previous.is_subset(&next) {
                reasons.push(format!("{path}: accepted JSON types were narrowed"));
            }
        }
    }
}

fn type_set(value: &Value) -> BTreeSet<String> {
    match value {
        Value::String(value) => BTreeSet::from([value.clone()]),
        Value::Array(values) => values
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => BTreeSet::new(),
    }
}

fn compare_enum(
    direction: SchemaDirection,
    previous: Option<&Value>,
    next: Option<&Value>,
    path: &str,
    reasons: &mut Vec<String>,
) {
    match (
        previous.and_then(Value::as_array),
        next.and_then(Value::as_array),
    ) {
        (None, Some(_)) => reasons.push(format!("{path}: an enum restriction was added")),
        (Some(previous), Some(next))
            if previous.iter().any(|value| !next.contains(value))
                || (direction == SchemaDirection::Output
                    && next.iter().any(|value| !previous.contains(value))) =>
        {
            reasons.push(format!("{path}: enum values changed"));
        }
        _ => {}
    }
}

/// An input union may gain branches: every old branch must survive unchanged,
/// and, for `oneOf`, each new branch must be provably disjoint from every old
/// one, or an old request could start matching two branches and be refused.
/// Any other change, and any change to an output union, is breaking.
fn compare_variants(
    direction: SchemaDirection,
    previous: &serde_json::Map<String, Value>,
    next: &serde_json::Map<String, Value>,
    keyword: &str,
    path: &str,
    reasons: &mut Vec<String>,
) {
    let (Some(old), Some(new)) = (
        previous.get(keyword).and_then(Value::as_array),
        next.get(keyword).and_then(Value::as_array),
    ) else {
        return compare_restriction_keyword(previous, next, keyword, path, reasons);
    };
    if direction == SchemaDirection::Output || old.iter().any(|branch| !new.contains(branch)) {
        return compare_restriction_keyword(previous, next, keyword, path, reasons);
    }
    let gained = new.iter().filter(|branch| !old.contains(branch));
    if keyword == "oneOf" {
        for branch in gained {
            if !old.iter().all(|old| branches_are_disjoint(old, branch)) {
                reasons.push(format!("{path}: `oneOf` gained a branch that may overlap"));
            }
        }
    }
}

/// Conservative: true only when no instance can match both branches, shown by
/// different pinned values, disjoint JSON types, or a required property the
/// other branch's closed object forbids. Serde's tagged enums take these shapes.
fn branches_are_disjoint(a: &Value, b: &Value) -> bool {
    let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else {
        return false;
    };
    let pinned = |branch: &serde_json::Map<String, Value>| -> Option<Vec<Value>> {
        branch
            .get("const")
            .map(|value| vec![value.clone()])
            .or_else(|| branch.get("enum").and_then(Value::as_array).cloned())
    };
    if let (Some(a), Some(b)) = (pinned(a), pinned(b)) {
        return a.iter().all(|value| !b.contains(value));
    }
    if let (Some(a), Some(b)) = (a.get("type"), b.get("type")) {
        let (a, b) = (type_set(a), type_set(b));
        let number = |set: &BTreeSet<String>| set.contains("number") || set.contains("integer");
        if a.is_disjoint(&b) && !(number(&a) && number(&b)) {
            return true;
        }
    }
    // `required` and `additionalProperties` hold only for objects; a branch
    // without `"type": "object"` also matches every string and number.
    let object_only = |branch: &serde_json::Map<String, Value>| {
        branch.get("type").map(type_set) == Some(BTreeSet::from(["object".to_owned()]))
    };
    if !object_only(a) && !object_only(b) {
        return false;
    }
    let forbids_required = |closed: &serde_json::Map<String, Value>,
                            other: &serde_json::Map<String, Value>| {
        closed.get("additionalProperties") == Some(&Value::Bool(false))
            && !closed.contains_key("patternProperties")
            && string_set(other.get("required")).iter().any(|name| {
                !closed
                    .get("properties")
                    .and_then(Value::as_object)
                    .is_some_and(|properties| properties.contains_key(name))
            })
    };
    if forbids_required(a, b) || forbids_required(b, a) {
        return true;
    }
    let (a_properties, b_properties) = (
        a.get("properties").and_then(Value::as_object),
        b.get("properties").and_then(Value::as_object),
    );
    let shared_required = string_set(a.get("required"));
    shared_required
        .intersection(&string_set(b.get("required")))
        .any(|name| {
            match (
                a_properties.and_then(|properties| properties.get(name)),
                b_properties.and_then(|properties| properties.get(name)),
            ) {
                (Some(a), Some(b)) => branches_are_disjoint(a, b),
                _ => false,
            }
        })
}

fn compare_restriction_keyword(
    previous: &serde_json::Map<String, Value>,
    next: &serde_json::Map<String, Value>,
    keyword: &str,
    path: &str,
    reasons: &mut Vec<String>,
) {
    if let Some(next) = next.get(keyword)
        && previous.get(keyword) != Some(next)
    {
        reasons.push(format!("{path}: `{keyword}` changed"));
    }
}

fn compare_semantic_keyword(
    previous: &serde_json::Map<String, Value>,
    next: &serde_json::Map<String, Value>,
    keyword: &str,
    path: &str,
    reasons: &mut Vec<String>,
) {
    if previous.get(keyword) != next.get(keyword)
        && (previous.contains_key(keyword) || next.contains_key(keyword))
    {
        reasons.push(format!("{path}: `{keyword}` changed"));
    }
}

fn compare_false_to_true_keyword(
    previous: &serde_json::Map<String, Value>,
    next: &serde_json::Map<String, Value>,
    keyword: &str,
    path: &str,
    reasons: &mut Vec<String>,
) {
    let previous = previous
        .get(keyword)
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let next = next.get(keyword).and_then(Value::as_bool).unwrap_or(false);
    if !previous && next {
        reasons.push(format!("{path}: `{keyword}` added a restriction"));
    }
}

fn compare_lower_bound(
    previous: &serde_json::Map<String, Value>,
    next: &serde_json::Map<String, Value>,
    keyword: &str,
    path: &str,
    reasons: &mut Vec<String>,
) {
    match (previous.get(keyword), next.get(keyword)) {
        (None, Some(_)) => {
            reasons.push(format!("{path}: `{keyword}` narrowed the accepted range"));
        }
        (Some(previous), Some(next)) if previous != next => {
            match (integer_value(previous), integer_value(next)) {
                (Some(previous), Some(next)) if next <= previous => {}
                _ => reasons.push(format!(
                    "{path}: `{keyword}` narrowed or ambiguously changed the accepted range"
                )),
            }
        }
        _ => {}
    }
}

fn compare_upper_bound(
    previous: &serde_json::Map<String, Value>,
    next: &serde_json::Map<String, Value>,
    keyword: &str,
    path: &str,
    reasons: &mut Vec<String>,
) {
    match (previous.get(keyword), next.get(keyword)) {
        (None, Some(_)) => {
            reasons.push(format!("{path}: `{keyword}` narrowed the accepted range"));
        }
        (Some(previous), Some(next)) if previous != next => {
            match (integer_value(previous), integer_value(next)) {
                (Some(previous), Some(next)) if next >= previous => {}
                _ => reasons.push(format!(
                    "{path}: `{keyword}` narrowed or ambiguously changed the accepted range"
                )),
            }
        }
        _ => {}
    }
}

fn integer_value(value: &Value) -> Option<i128> {
    value
        .as_i64()
        .map(i128::from)
        .or_else(|| value.as_u64().map(i128::from))
}

fn compare_subschema_keyword(
    direction: SchemaDirection,
    previous: &serde_json::Map<String, Value>,
    next: &serde_json::Map<String, Value>,
    keyword: &str,
    path: &str,
    reasons: &mut Vec<String>,
) {
    match (previous.get(keyword), next.get(keyword)) {
        (None, Some(_)) => reasons.push(format!("{path}: `{keyword}` added a restriction")),
        (Some(previous), Some(next)) => {
            compare_at(
                direction,
                previous,
                next,
                &format!("{path}/{keyword}"),
                reasons,
            );
        }
        _ => {}
    }
}

fn compare_additional_properties(
    direction: SchemaDirection,
    previous: &serde_json::Map<String, Value>,
    next: &serde_json::Map<String, Value>,
    path: &str,
    reasons: &mut Vec<String>,
) {
    let previous = previous.get("additionalProperties");
    let next = next.get("additionalProperties");
    match (previous, next) {
        (None | Some(Value::Bool(true)), Some(Value::Bool(false) | Value::Object(_))) => reasons
            .push(format!(
                "{path}: `additionalProperties` became more restrictive"
            )),
        (Some(previous @ Value::Object(_)), Some(next @ Value::Object(_))) => compare_at(
            direction,
            previous,
            next,
            &format!("{path}/additionalProperties"),
            reasons,
        ),
        (Some(Value::Object(_)), Some(Value::Bool(false))) => reasons.push(format!(
            "{path}: `additionalProperties` changed from schema-constrained to forbidden"
        )),
        _ => {}
    }
}

fn compare_named_subschemas(
    direction: SchemaDirection,
    previous: &serde_json::Map<String, Value>,
    next: &serde_json::Map<String, Value>,
    keyword: &str,
    path: &str,
    reasons: &mut Vec<String>,
) {
    let Some(previous) = previous.get(keyword).and_then(Value::as_object) else {
        return;
    };
    let next = next.get(keyword).and_then(Value::as_object);
    for (name, previous_schema) in previous {
        let nested_path = format!("{path}/{keyword}/{name}");
        match next.and_then(|schemas| schemas.get(name)) {
            Some(next_schema) => compare_at(
                direction,
                previous_schema,
                next_schema,
                &nested_path,
                reasons,
            ),
            None => reasons.push(format!("{nested_path}: referenced schema was removed")),
        }
    }
}

fn string_set(value: Option<&Value>) -> BTreeSet<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SchemaError {
    #[error("external schema reference is forbidden: {0}")]
    ExternalReference(String),
    #[error("unsupported JSON Schema dialect: {0}")]
    UnsupportedDialect(String),
    #[error("invalid JSON Schema: {0}")]
    InvalidSchema(String),
    #[error("invalid example: {0}")]
    InvalidInstance(String),
    #[error("schema version is invalid")]
    InvalidVersion,
    #[error("breaking schema change requires a version bump: {}", .0.join("; "))]
    BreakingChangeWithoutVersionBump(Vec<String>),
}

#[cfg(test)]
#[path = "schema_tests.rs"]
mod schema_tests;
