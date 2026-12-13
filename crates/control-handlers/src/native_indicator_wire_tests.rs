use super::*;
#[test]
fn volume_catalog_exposes_source_provenance_and_validates_average_inputs() {
    let entry = catalog()
        .into_iter()
        .find(|entry| entry.native_id == "native.volume")
        .unwrap();
    assert_eq!(
        entry.source_note.as_deref(),
        Some(quantick_indicators::native::VOLUME_SOURCE_NOTE)
    );
    let values = inputs(
        "native.volume",
        &[],
        &BTreeMap::from([
            ("show_average".into(), Value::Bool(true)),
            ("length".into(), Value::Int(3)),
        ]),
    )
    .unwrap();
    assert_eq!(values, vec![InputValue::Bool(true), InputValue::Int(3)]);
    for length in [0, 501] {
        assert!(
            inputs(
                "native.volume",
                &values,
                &BTreeMap::from([("length".into(), Value::Int(length))])
            )
            .is_err()
        );
    }
}
#[test]
fn native_input_patches_validate_every_field_before_dispatch() {
    let good = BTreeMap::from([
        ("len".into(), Value::Int(17)),
        ("source".into(), Value::Source("volume".into())),
    ]);
    let values = inputs("native.ema", &[], &good).unwrap();
    assert_eq!(
        values,
        vec![InputValue::Int(17), InputValue::Source(SourceId::Volume)]
    );
    for patch in [
        BTreeMap::from([("len".into(), Value::Int(0))]),
        BTreeMap::from([("len".into(), Value::Bool(true))]),
        BTreeMap::from([("source".into(), Value::Source("missing".into()))]),
        BTreeMap::from([("missing".into(), Value::Int(1))]),
    ] {
        assert!(inputs("native.ema", &values, &patch).is_err());
    }
    assert!(inputs("native.cvd", &[], &good).is_err());
    assert!(inputs("missing", &[], &BTreeMap::new()).is_err());
    for width in [f32::NAN, f32::INFINITY, 0.0, 8.1] {
        assert!(
            PlotStyle {
                width: Some(width),
                ..PlotStyle::default()
            }
            .validate()
            .is_err()
        );
    }
    assert!(
        PlotStyle {
            width: Some(0.5),
            ..PlotStyle::default()
        }
        .validate()
        .is_ok()
    );
}
#[test]
fn new_native_contracts_are_valid_and_require_retry_keys() {
    let edit = quantick_control_host::authority::spec_descriptor::<EditInput, EditResult>(&EDIT);
    assert_eq!(edit.idempotency, IdempotencyPolicy::Required);
    assert!(
        quantick_control_host::authority::spec_descriptor::<ListInput, ListResult>(&LIST).read_only
    );
    assert!(serde_json::from_value::<EditInput>(serde_json::json!({"target":{"tab_id":"0","pane_id":"0"},"operation":{"action":"remove","slot_id":"0","extra":true}})).is_err());
}
