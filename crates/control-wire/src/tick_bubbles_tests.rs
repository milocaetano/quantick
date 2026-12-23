use super::*;
use serde_json::json;

#[test]
fn preset_is_required_and_nullable() {
    let base = json!({"tab_id": "1", "pane_id": "2"});
    let error = serde_json::from_value::<TickBubblesInput>(base.clone())
        .expect_err("an omitted preset must not read as a strip");
    assert!(error.to_string().contains("preset"), "{error}");
    let mut strip = base.clone();
    strip["preset"] = serde_json::Value::Null;
    assert_eq!(
        serde_json::from_value::<TickBubblesInput>(strip)
            .unwrap()
            .preset,
        None
    );
    let mut named = base;
    named["preset"] = json!("Crypto default");
    assert_eq!(
        serde_json::from_value::<TickBubblesInput>(named)
            .unwrap()
            .preset
            .as_deref(),
        Some("Crypto default")
    );
    let schema = quantick_control::schema::generated_schema::<TickBubblesInput>();
    assert_eq!(schema["required"], json!(["tab_id", "pane_id", "preset"]));
    let mut tuned = json!({"tab_id": "1", "pane_id": "2", "preset": "p"});
    tuned["opacity"] = json!("0.6");
    let tuned = serde_json::from_value::<TickBubblesInput>(tuned).unwrap();
    assert_eq!(
        tuned.opacity.as_ref().map(CanonicalDecimal::as_str),
        Some("0.6")
    );
    assert_eq!(
        schema["properties"]["preset"]["type"],
        json!(["string", "null"])
    );
}

/// Peak spheres are gone, and the version 1 schema still publishes their
/// switch: the call reads whole, for its handler to refuse by name.
#[test]
fn the_released_peak_spheres_switch_still_reads() {
    let call = json!({"tab_id": "1", "pane_id": "2", "preset": "p", "peak_spheres": true});
    let call = serde_json::from_value::<TickBubblesInput>(call).unwrap();
    assert_eq!(call.peak_spheres, Some(true));
    let schema = quantick_control::schema::generated_schema::<TickBubblesInput>();
    assert_eq!(
        schema["properties"]["peak_spheres"]["type"],
        json!(["boolean", "null"])
    );
}
