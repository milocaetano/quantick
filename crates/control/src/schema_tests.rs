use serde_json::json;

use super::*;

#[test]
fn optional_property_is_additive_but_required_property_is_breaking() {
    let previous = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": {"a": {"type": "string"}},
        "required": ["a"]
    });
    let optional = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": {"a": {"type": "string"}, "b": {"type": "integer"}},
        "required": ["a"]
    });
    assert_eq!(
        compare_schemas(SchemaDirection::Output, &previous, &optional),
        Compatibility::Additive
    );
    let required = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": {"a": {"type": "string"}, "b": {"type": "integer"}},
        "required": ["a", "b"]
    });
    assert!(compare_schemas(SchemaDirection::Output, &previous, &required).is_breaking());
    assert!(
        require_compatible_version(SchemaDirection::Output, 1, &previous, 1, &required).is_err()
    );
    assert!(
        require_compatible_version(SchemaDirection::Output, 1, &previous, 2, &required).is_ok()
    );
}

#[test]
fn patterns_that_need_a_backtracking_engine_are_refused_at_the_door() {
    // The classic catastrophic case: matching `^(?=(a+)+b)` against a
    // string of 'a's is exponential. Left to its default engine
    // `jsonschema` would compile it and run it against every request
    // payload, so a module could stall the host with a descriptor well
    // under the size cap. With the linear-time engine selected, `build`
    // refuses it as an invalid schema.
    assert!(matches!(
        validate_schema(&json!({"type": "string", "pattern": "^(?=(a+)+b)"})),
        Err(SchemaError::InvalidSchema(_))
    ));

    // Nested and `patternProperties` keys are patterns too.
    assert!(matches!(
        validate_schema(&json!({
            "type": "object",
            "properties": {"inner": {"type": "string", "pattern": r"(\w)\1"}}
        })),
        Err(SchemaError::InvalidSchema(_))
    ));
    assert!(matches!(
        validate_schema(&json!({
            "type": "object",
            "patternProperties": {"^(?!x)": {"type": "string"}}
        })),
        Err(SchemaError::InvalidSchema(_))
    ));

    // A pattern in a data position is data, not a pattern: the engine, not
    // a shape-based walk, decides what is refused.
    assert!(
        validate_schema(&json!({
            "type": "object",
            "examples": [{"pattern": "(?=x)"}],
            "default": {"pattern": "(a+)+\\1"}
        }))
        .is_ok()
    );

    // The guard asks the linear-time engine, not a blacklist of characters,
    // so a busy-looking pattern it can run stays allowed. Nested alternation
    // and repetition are linear there, and the shipped identifier patterns
    // have to keep passing.
    assert!(validate_schema(&json!({"type": "string", "pattern": "(a|a)*$"})).is_ok());
    assert!(
        validate_schema(&json!({
            "type": "string",
            "pattern": r"^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*){0,7}$"
        }))
        .is_ok()
    );
}

#[test]
fn external_refs_are_rejected() {
    for keyword in ["$ref", "$dynamicRef"] {
        assert!(matches!(
            validate_schema(&json!({(keyword): "https://example.invalid/schema"})),
            Err(SchemaError::ExternalReference(_))
        ));
    }
}

#[test]
fn an_explicit_schema_dialect_must_be_draft_2020_12() {
    assert!(matches!(
        validate_schema(&json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object"
        })),
        Err(SchemaError::UnsupportedDialect(_))
    ));
    assert!(validate_schema(&json!({"type": "object"})).is_ok());
}

#[test]
fn an_admitted_schema_shares_its_validator_and_a_refused_one_stays_refused() {
    let schema = json!({"type": "object", "required": ["shared_validator_probe"]});
    let first = CompiledSchema::new(&schema).unwrap();
    let second = CompiledSchema::new(&schema).unwrap();
    assert!(Arc::ptr_eq(&first.validator, &second.validator));
    assert!(second.validate(&json!({})).is_err());
    assert!(
        second
            .validate(&json!({"shared_validator_probe": 1}))
            .is_ok()
    );

    let refused = json!({"type": "string", "pattern": "^(?=a)shared"});
    for _ in 0..2 {
        assert!(matches!(
            CompiledSchema::new(&refused),
            Err(SchemaError::InvalidSchema(_))
        ));
    }
}

fn unit_variant(tag: &str) -> Value {
    json!({"type": "string", "const": tag})
}

fn struct_variant(tag: &str) -> Value {
    json!({
        "type": "object",
        "properties": {tag: {"type": "integer"}},
        "required": [tag],
        "additionalProperties": false
    })
}

fn tagged_variant(kind: &str) -> Value {
    json!({
        "type": "object",
        "properties": {"kind": {"type": "string", "const": kind}},
        "required": ["kind"]
    })
}

#[test]
fn a_gained_variant_is_additive_only_in_an_input_schema() {
    let one_of = |branches: Vec<Value>| json!({"oneOf": branches});
    let previous_one_of = one_of(vec![unit_variant("hide"), struct_variant("zoom")]);
    let rows = [
        (
            "enum gains a value",
            json!({"enum": ["ready"]}),
            json!({"enum": ["ready", "paused"]}),
            true,
        ),
        (
            "oneOf gains a struct variant",
            previous_one_of.clone(),
            one_of(vec![
                unit_variant("hide"),
                struct_variant("zoom"),
                struct_variant("scope"),
            ]),
            true,
        ),
        (
            "oneOf gains a unit variant",
            previous_one_of.clone(),
            one_of(vec![
                unit_variant("hide"),
                unit_variant("show"),
                struct_variant("zoom"),
            ]),
            true,
        ),
        (
            "internally tagged oneOf gains a kind",
            one_of(vec![tagged_variant("visible")]),
            one_of(vec![tagged_variant("visible"), tagged_variant("range")]),
            true,
        ),
        (
            "anyOf gains a branch",
            json!({"anyOf": [{"type": "string"}]}),
            json!({"anyOf": [{"type": "string"}, {"type": "null"}]}),
            true,
        ),
    ];
    for (row, previous, next, input_additive) in rows {
        assert_eq!(
            !compare_schemas(SchemaDirection::Input, &previous, &next).is_breaking(),
            input_additive,
            "{row}: input"
        );
        assert!(
            compare_schemas(SchemaDirection::Output, &previous, &next).is_breaking(),
            "{row}: output stays strict"
        );
    }
}

#[test]
fn losing_changing_or_overlapping_a_variant_stays_breaking_in_an_input_schema() {
    let previous = json!({"oneOf": [unit_variant("hide"), struct_variant("zoom")]});
    let rows = [
        (
            "enum loses a value",
            json!({"enum": ["ready", "paused"]}),
            json!({"enum": ["ready"]}),
        ),
        (
            "enum swaps a value",
            json!({"enum": ["ready"]}),
            json!({"enum": ["paused"]}),
        ),
        (
            "oneOf loses a branch",
            previous.clone(),
            json!({"oneOf": [unit_variant("hide")]}),
        ),
        (
            "oneOf changes a branch",
            previous.clone(),
            json!({"oneOf": [unit_variant("hide"), struct_variant("pan")]}),
        ),
        (
            "oneOf gains a branch an old request also matches",
            previous.clone(),
            json!({"oneOf": [unit_variant("hide"), struct_variant("zoom"), {"type": "string"}]}),
        ),
        (
            "oneOf gains an open object beside a closed one",
            json!({"oneOf": [tagged_variant("visible")]}),
            json!({"oneOf": [tagged_variant("visible"), {"type": "object"}]}),
        ),
        (
            "untyped closed and required branches both match a string",
            json!({"oneOf": [{"additionalProperties": false}]}),
            json!({"oneOf": [{"additionalProperties": false}, {"required": ["x"]}]}),
        ),
        (
            "a closed branch's pattern properties admit the gained branch's key",
            json!({"oneOf": [{
                "type": "object",
                "patternProperties": {"^x": {}},
                "additionalProperties": false
            }]}),
            json!({"oneOf": [
                {"type": "object", "patternProperties": {"^x": {}}, "additionalProperties": false},
                {"type": "object", "required": ["xy"]}
            ]}),
        ),
        (
            "oneOf appears",
            json!({}),
            json!({"oneOf": [unit_variant("hide")]}),
        ),
    ];
    for (row, previous, next) in rows {
        assert!(
            compare_schemas(SchemaDirection::Input, &previous, &next).is_breaking(),
            "{row}"
        );
    }
}

#[test]
fn a_gained_input_variant_needs_no_version_bump_under_nested_definitions() {
    let schema = |branches: Vec<Value>| {
        json!({
            "type": "object",
            "properties": {"choice": {"$ref": "#/$defs/Intent"}},
            "required": ["choice"],
            "$defs": {"Intent": {"oneOf": branches}}
        })
    };
    let previous = schema(vec![unit_variant("hide")]);
    let next = schema(vec![unit_variant("hide"), struct_variant("scope")]);
    assert_eq!(
        require_compatible_version(SchemaDirection::Input, 1, &previous, 1, &next),
        Ok(Compatibility::Additive)
    );
    assert!(matches!(
        require_compatible_version(SchemaDirection::Output, 1, &previous, 1, &next),
        Err(SchemaError::BreakingChangeWithoutVersionBump(_))
    ));
}

#[test]
fn a_file_name_declares_its_direction() {
    for (name, direction) in [
        ("alerts-create-input-v1.schema.json", SchemaDirection::Input),
        ("handshake-request-v1.schema.json", SchemaDirection::Input),
        (
            "observer-chart-window-query-v1.schema.json",
            SchemaDirection::Input,
        ),
        ("request-envelope-v1.schema.json", SchemaDirection::Input),
        (
            "alerts-create-result-v1.schema.json",
            SchemaDirection::Output,
        ),
        (
            "alerts-script-fired-event-v1.schema.json",
            SchemaDirection::Output,
        ),
        ("response-envelope-v1.schema.json", SchemaDirection::Output),
        ("page-cursor-v1.schema.json", SchemaDirection::Output),
    ] {
        assert_eq!(SchemaDirection::of_file_name(name), direction, "{name}");
    }
}
