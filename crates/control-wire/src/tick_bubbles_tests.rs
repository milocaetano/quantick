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

/// Peak spheres are gone: every value of the switch is refused by name, and
/// the version 1 schema still publishes it.
#[test]
fn a_call_that_sends_peak_spheres_is_refused_by_name() {
    for value in [json!(true), json!(false), json!(null), json!("yes")] {
        let call = json!({"tab_id": "1", "pane_id": "2", "preset": "p", "peak_spheres": value});
        let error = serde_json::from_value::<TickBubblesInput>(call).unwrap_err();
        assert!(
            error.to_string().contains("unknown field `peak_spheres`"),
            "{error}"
        );
    }
    let schema = quantick_control::schema::generated_schema::<TickBubblesInput>();
    assert_eq!(
        schema["properties"]["peak_spheres"]["type"],
        json!(["boolean", "null"])
    );
}
