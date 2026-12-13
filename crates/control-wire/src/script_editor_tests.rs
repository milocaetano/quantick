use super::*;
use quantick_indicators::{InputSpec, InputValue};
fn float(value: &str) -> NumericValue {
    NumericValue::Float(quantick_control::wire::CanonicalDecimal::new(value).unwrap())
}
#[test]
fn numeric_update_checks_name_type_ranges_options_and_finite_values() {
    let specs = vec![
        InputSpec::Int {
            name: "length".into(),
            title: "Length".into(),
            default: 9,
            min: Some(1),
            max: Some(30),
            step: None,
            options: vec![4, 9, 17],
        },
        InputSpec::Float {
            name: "factor".into(),
            title: "Factor".into(),
            default: 1.0,
            min: Some(0.0),
            max: Some(3.0),
            step: None,
            options: vec![],
        },
    ];
    let saved = vec![InputValue::Int(17), InputValue::Float(2.0)];
    let changed = update_numeric_input(&specs, &saved, "length", &NumericValue::Int(4)).unwrap();
    assert_eq!(changed, vec![InputValue::Int(4), InputValue::Float(2.0)]);
    assert_eq!(
        update_numeric_input(&specs, &changed, "length", &NumericValue::Int(4)).unwrap(),
        changed
    );
    for (name, value) in [
        ("missing", NumericValue::Int(4)),
        ("length", float("4")),
        ("length", NumericValue::Int(0)),
        ("length", NumericValue::Int(31)),
        ("length", NumericValue::Int(5)),
        ("factor", float(&"9".repeat(400))),
        ("factor", float(&"9".repeat(401))),
        ("factor", float("-1")),
        ("factor", float("4")),
    ] {
        assert!(update_numeric_input(&specs, &saved, name, &value).is_err());
    }
    assert_eq!(
        capture_numeric_inputs(&specs, &changed)[0].value,
        NumericValue::Int(4)
    );
    for invalid in ["NaN", "inf", "-inf", "1e0", "1.0"] {
        assert!(quantick_control::wire::CanonicalDecimal::new(invalid).is_err());
    }
    assert_eq!(
        NumericValue::from_input(&InputValue::Float(-0.0)),
        Some(float("0"))
    );
    assert!(
        quantick_control::canonical::validate_control_value(
            &serde_json::to_value(capture_numeric_inputs(&specs, &changed)).unwrap()
        )
        .is_ok()
    );
    let duplicate = vec![specs[0].clone(), specs[0].clone()];
    assert!(update_numeric_input(&duplicate, &[], "length", &NumericValue::Int(4)).is_err());
    let floats = [InputSpec::Float {
        name: "option".into(),
        title: "Option".into(),
        default: 1.0,
        min: None,
        max: None,
        step: None,
        options: vec![1.0, 2.0],
    }];
    assert!(update_numeric_input(&floats, &[], "option", &float("1.5")).is_err());
    assert!(update_numeric_input(&floats, &[], "option", &float("2")).is_ok());
}
