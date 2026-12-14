use super::*;
use serde_json::json;

/// Test agent D3: peak spheres imply zoom regions, and the readback says so
/// even for a look whose own zoom switch is off.
#[test]
fn peak_spheres_read_back_with_their_zoom_regions() {
    let style = quantick_orderflow::TickBubbleStyle {
        peak_spheres: Some(true),
        ..quantick_orderflow::TickBubbleStyle::fixed(1.0)
    };
    assert!(!style.zoom_regions);
    let snapshot = TickBubblesSnapshot::from(style);
    assert!(snapshot.peak_spheres && snapshot.zoom_regions);
    let off = TickBubblesSnapshot::from(quantick_orderflow::TickBubbleStyle {
        peak_spheres: None,
        ..style
    });
    assert!(!off.zoom_regions);
}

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
    named["preset"] = json!("Binance BTC Spot spheres");
    assert_eq!(
        serde_json::from_value::<TickBubblesInput>(named)
            .unwrap()
            .preset
            .as_deref(),
        Some("Binance BTC Spot spheres")
    );
    let schema = quantick_control::schema::generated_schema::<TickBubblesInput>();
    assert_eq!(schema["required"], json!(["tab_id", "pane_id", "preset"]));
    let mut tuned = json!({"tab_id": "1", "pane_id": "2", "preset": "p"});
    tuned["peak_spheres"] = json!(true);
    tuned["opacity"] = json!("0.6");
    let tuned = serde_json::from_value::<TickBubblesInput>(tuned).unwrap();
    assert_eq!(tuned.peak_spheres, Some(true));
    assert_eq!(
        tuned.opacity.as_ref().map(CanonicalDecimal::as_str),
        Some("0.6")
    );
    assert_eq!(
        schema["properties"]["preset"]["type"],
        json!(["string", "null"])
    );
}
