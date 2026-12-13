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
        compare_schemas(&previous, &optional),
        Compatibility::Additive
    );
    let required = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": {"a": {"type": "string"}, "b": {"type": "integer"}},
        "required": ["a", "b"]
    });
    assert!(compare_schemas(&previous, &required).is_breaking());
    assert!(require_compatible_version(1, &previous, 1, &required).is_err());
    assert!(require_compatible_version(1, &previous, 2, &required).is_ok());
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
