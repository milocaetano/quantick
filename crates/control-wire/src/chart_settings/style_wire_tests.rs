use super::*;
use serde_json::json;

#[test]
fn a_document_without_the_time_grid_decodes_with_it_off() {
    let document = encode(&toml_style());
    assert_eq!(document["canvas"]["time_grid_enabled"], json!(false));
    let mut older = document.clone();
    older["canvas"]
        .as_object_mut()
        .unwrap()
        .remove("time_grid_enabled");
    assert_eq!(decode(older).unwrap(), toml_style());
    let mut on = document;
    on["canvas"]["time_grid_enabled"] = json!(true);
    assert_ne!(decode(on).unwrap(), toml_style());
}

#[test]
fn canonical_style_geometry_roundtrips_and_refuses_noncanonical_inputs() {
    let style: StyleFile = toml_style();
    let document = encode(&style);
    quantick_control::canonical::validate_control_value(&document).unwrap();
    assert_eq!(decode(document.clone()).unwrap(), style);
    for invalid in [
        json!("0.50"),
        json!("-0"),
        json!("NaN"),
        json!("1e2"),
        json!(0.5),
        Value::Null,
    ] {
        let mut candidate = document.clone();
        candidate["candles"]["gap_px"] = invalid;
        assert!(decode(candidate).is_err());
    }
    for invalid in [Value::Null, json!([]), json!({"candles": 1})] {
        assert!(decode(invalid).is_err());
    }
}

pub(in crate::chart_settings) fn toml_style() -> StyleFile {
    // The persisted chart default covers every decimal field, including fractions.
    serde_json::from_value(json!({
        "candles": {"outline_only":false,"bull_fill":[1,2,3],"bear_fill":[4,5,6],
            "bull_outline":[1,2,3],"bear_outline":[4,5,6],"fill_opacity":0.2,
            "outline_opacity":1.0,"outline_width":0.5,"show_wicks":true,
            "custom_wick_color":false,"wick":[1,2,3],"wick_opacity":1.0,
            "wick_width":1.0,"body_width_frac":0.1,"gap_px":4.5,
            "corner_radius":0.0,"min_body_height":1.0,"forming_opacity":0.75},
        "canvas":{"background_enabled":true,"background":[0,0,0],
            "grid_enabled":true,"grid":[1,2,3],"grid_opacity":0.1}
    }))
    .unwrap()
}
