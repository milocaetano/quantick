use super::super::{CHART_SETTINGS, ChartSettingsInput, ChartSettingsResult};
use quantick_control::limits::CONTROL_CAPABILITY_DESCRIPTOR_MAX_BYTES;
use quantick_control::schema::{CompiledSchema, generated_schema};
use quantick_control_host::authority::spec_descriptor;
use serde_json::{Value, json};

/// The style document as each published schema carries it.
fn style_of(schema: &Value) -> &Value {
    let update = schema["oneOf"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|variant| variant["properties"]["action"]["const"] == "update_candles");
    match update {
        Some(variant) => &variant["properties"]["style"],
        None => &schema["properties"]["effective_style"]["anyOf"][0],
    }
}

#[test]
fn every_ownership_marker_states_its_explicit_default_and_the_descriptor_fits() {
    for schema in [
        generated_schema::<ChartSettingsInput>(),
        generated_schema::<ChartSettingsResult>(),
    ] {
        let marker = &schema["$defs"][super::OWNERSHIP_MARKER];
        assert_eq!(marker["default"], json!("explicit"), "{marker}");
        assert_eq!(marker["enum"], json!(["theme", "explicit"]));
        let markers = style_of(&schema)["properties"]["ownership"]["properties"]
            .as_object()
            .expect("an ownership object");
        assert_eq!(markers.len(), 12, "{markers:?}");
        for (field, value) in markers {
            assert_eq!(
                value["$ref"],
                json!(format!("#/$defs/{}", super::OWNERSHIP_MARKER)),
                "{field}"
            );
        }
        CompiledSchema::new(&schema).expect("the schema compiles with its reference");
    }
    let bytes = serde_json::to_vec(&spec_descriptor::<ChartSettingsInput, ChartSettingsResult>(
        &CHART_SETTINGS,
    ))
    .unwrap()
    .len();
    assert!(
        bytes <= CONTROL_CAPABILITY_DESCRIPTOR_MAX_BYTES,
        "chart settings descriptor is {bytes} bytes"
    );
}
