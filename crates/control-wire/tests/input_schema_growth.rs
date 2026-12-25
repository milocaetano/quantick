#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Contract section 4: a request schema that gains a variant is additive, and
//! a result schema that gains one is not. Every public wire type's own schema
//! is grown by one string variant and compared both ways.

mod common;

use common::catalog::SCHEMAS;
use quantick_control::schema::{Compatibility, SchemaDirection, compare_schemas, validate_schema};
use serde_json::Value;

const NEW_VARIANT: &str = "variant_added_later";

/// Add `NEW_VARIANT` to the first string `enum` a schema declares for a
/// plain property or definition, outside any `oneOf`, `anyOf` or `allOf`.
/// `false` when it declares none.
fn grow(schema: &mut Value) -> bool {
    let Value::Object(object) = schema else {
        return false;
    };
    let string = object.get("type") == Some(&Value::String("string".into()));
    if let (true, Some(Value::Array(variants))) = (string, object.get_mut("enum")) {
        variants.push(Value::String(NEW_VARIANT.into()));
        return true;
    }
    for key in ["$defs", "properties"] {
        if let Some(Value::Object(children)) = object.get_mut(key) {
            for child in children.values_mut() {
                if grow(child) {
                    return true;
                }
            }
        }
    }
    for key in ["items", "additionalProperties"] {
        if let Some(child) = object.get_mut(key)
            && grow(child)
        {
            return true;
        }
    }
    false
}

/// The types whose schema holds a plain string enum, grown: each stays a valid
/// schema, an input that gained the variant is additive, and a result that
/// gained it is breaking.
#[test]
fn a_gained_variant_is_additive_in_a_request_and_breaking_in_a_result() {
    let mut grown = 0;
    for (name, schema) in SCHEMAS {
        let before = schema();
        let mut after = before.clone();
        if !grow(&mut after) {
            continue;
        }
        grown += 1;
        validate_schema(&after).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(
            compare_schemas(SchemaDirection::Input, &before, &after),
            Compatibility::Additive,
            "{name}: a request that gained a variant must stay additive",
        );
        assert!(
            compare_schemas(SchemaDirection::Output, &before, &after).is_breaking(),
            "{name}: a result that gained a variant must stay breaking",
        );
        assert!(
            compare_schemas(SchemaDirection::Input, &after, &before).is_breaking(),
            "{name}: a request that lost a variant must stay breaking",
        );
    }
    assert!(grown > 10, "only {grown} wire schemas hold a string enum");
}
