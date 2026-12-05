//! The schema walk the drift check reads a readback's paths through, and the
//! placeholder fill it checks a replay sample through.

use serde_json::json;

use super::*;

/// The schema walk, on a schema written here rather than generated: `$ref`
/// into `$defs`, an optional wrapped in `anyOf`, and arrays by `items`.
#[test]
fn the_schema_walk_follows_refs_optionals_and_arrays() {
    let schema = json!({
        "type": "object",
        "properties": {
            "tabs": { "type": "array", "items": { "$ref": "#/$defs/Tab" } },
            "note": { "anyOf": [{ "$ref": "#/$defs/Note" }, { "type": "null" }] }
        },
        "$defs": {
            "Tab": {
                "type": "object",
                "properties": { "label": { "type": "string" } }
            },
            "Note": {
                "type": "object",
                "properties": { "text": { "type": "string" } }
            }
        }
    });
    assert!(schema_has_path(&schema, "tabs[].label"));
    assert!(schema_has_path(&schema, "note.text"));
    assert!(
        !schema_has_path(&schema, "tabs.label"),
        "an array is not an object"
    );
    assert!(!schema_has_path(&schema, "tabs[].name"));
    assert!(!schema_has_path(&schema, "missing"));
}

/// A sample's placeholders stand for whole JSON values; a `{` opening an
/// object is left alone, and a name outside the whitelist is refused rather
/// than sent.
#[test]
fn a_sample_fills_only_the_whitelisted_placeholders() {
    let facts = probe_facts();
    let cases: [(&str, &str, Result<serde_json::Value, &str>); 5] = [
        (
            "constant",
            r#"{"on": {"nested": true}}"#,
            Ok(json!({ "on": { "nested": true } })),
        ),
        (
            "tab and pane",
            r#"{"tab_id": {tab_id}, "pane_id": {pane_id}}"#,
            Ok(json!({ "tab_id": "1", "pane_id": "1" })),
        ),
        (
            "anchors",
            r#"{"anchors": {anchors}}"#,
            Ok(json!({ "anchors": facts.anchors })),
        ),
        (
            "unknown name",
            r#"{"slot": {slot_id}}"#,
            Err("`{slot_id}` is not a sample placeholder"),
        ),
        ("not JSON", r#"{"on": }"#, Err("is not JSON")),
    ];
    for (name, input, expected) in cases {
        match (facts.fill(input), expected) {
            (Ok(filled), Ok(wanted)) => assert_eq!(filled, wanted, "{name}"),
            (Err(error), Err(wanted)) => assert!(error.contains(wanted), "{name}: {error}"),
            (got, wanted) => panic!("{name}: got {got:?}, wanted {wanted:?}"),
        }
    }
}
