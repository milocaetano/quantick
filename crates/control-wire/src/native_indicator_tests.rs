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
fn a_time_of_day_is_text_in_the_form_that_compares_in_order() {
    let spec = InputSpec::Time {
        name: "from".into(),
        title: "From".into(),
        default: "12:00".into(),
    };
    let text = |text: &str| Value::Str(text.into());
    let set = text("09:30").validate(&spec).unwrap();
    assert_eq!(set, InputValue::Str("09:30".into()));
    for wrong in [text("noon"), text("9:30"), text("25:00"), Value::Int(930)] {
        let why = wrong.validate(&spec).unwrap_err().to_string();
        assert!(why.contains("such as 09:30"), "{wrong:?}: {why}");
    }
    let snapshot = crate::analysis::input_snapshot(&spec, Some(&set));
    assert_eq!(snapshot.kind, "time");
    assert_eq!(snapshot.value.as_deref(), Some("09:30"), "no free text");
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

/// What an input takes, in words an agent can act on without its source.
#[test]
fn an_input_says_what_it_takes_and_its_default() {
    let (name, title) = (|| "n".to_owned(), || "N".to_owned());
    let int = |min, max, options| InputSpec::Int {
        name: name(),
        title: title(),
        default: 3,
        min,
        max,
        step: None,
        options,
    };
    let rows = [
        (int(None, None, vec![]), "a whole number"),
        (int(Some(1), None, vec![]), "a whole number of 1 or more"),
        (int(None, Some(9), vec![]), "a whole number of 9 or less"),
        (int(Some(1), Some(9), vec![]), "a whole number from 1 to 9"),
        (int(Some(1), Some(9), vec![3, 5]), "one of 3, 5"),
    ];
    for (spec, takes) in rows {
        let says = format!(r#"{takes}; {{"type":"int","value":3}} by default"#);
        assert_eq!(accepted(&spec), says);
        let refused = Value::Bool(true).validate(&spec).unwrap_err().to_string();
        assert!(refused.ends_with(&says), "{refused}");
    }
    let bool = InputSpec::Bool {
        name: name(),
        title: title(),
        default: true,
    };
    assert_eq!(
        accepted(&bool),
        r#"true or false; {"type":"bool","value":true} by default"#
    );
}
