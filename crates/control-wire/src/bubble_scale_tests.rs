use super::*;

#[test]
fn bubble_scale_validation_rejects_nonfinite_and_out_of_range_values() {
    let mut input = BubbleScaleInput {
        tab_id: WireU64::new(1),
        pane_id: WireU64::new(2),
        target: BubbleScaleTarget::Tape,
        scale: CanonicalDecimal::new("1").unwrap(),
    };
    for value in [MIN_BUBBLE_DISPLAY_SCALE, 1.0, MAX_BUBBLE_DISPLAY_SCALE] {
        input.scale = CanonicalDecimal::new(value.to_string()).unwrap();
        assert_eq!(input.validated_scale().unwrap(), value);
    }
    for value in ["0", "-1", "4", "0.2499999999", "3.00000001"] {
        input.scale = CanonicalDecimal::new(value).unwrap();
        assert!(input.validated_scale().is_err());
    }
    input.scale = CanonicalDecimal::new("9".repeat(400)).unwrap();
    assert!(input.validated_scale().is_err());
    for value in ["NaN", "inf", "-inf", "1.0", "1e0"] {
        assert!(CanonicalDecimal::new(value).is_err());
    }
}

#[test]
fn bubble_scale_schemas_and_results_use_control_decimal_strings() {
    use quantick_control::canonical::validate_control_value;
    let descriptor = quantick_control_host::authority::spec_descriptor::<
        BubbleScaleInput,
        BubbleScaleResult,
    >(&BUBBLE_SCALE);
    assert!(validate_control_value(&descriptor.input_schema).is_ok());
    assert!(validate_control_value(&descriptor.output_schema).is_ok());
    let input: BubbleScaleInput = serde_json::from_value(serde_json::json!({
        "tab_id": "1", "pane_id": "2", "target": "candle", "scale": "0.5"
    }))
    .unwrap();
    let result = serde_json::to_value(input.result(0.5, true).unwrap()).unwrap();
    assert_eq!(result["scale"], "0.5");
    assert!(validate_control_value(&result).is_ok());
}
