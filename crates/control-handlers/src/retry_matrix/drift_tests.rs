//! The schema walk the drift check reads a readback's paths through.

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
