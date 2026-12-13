use super::*;

#[test]
fn chart_positions_round_trip_without_quantizing_slot_boundaries() {
    for value in [0.0, -0.0, 0.5004, 0.50000006, 7.5004, 100_000.51] {
        let encoded = canonical_bar_position(value).unwrap();
        assert_eq!(parse_bar_position(&encoded).unwrap(), value);
    }
    for value in [f32::NAN, f32::INFINITY, -1.0, f32::MAX, f32::MIN_POSITIVE] {
        assert!(canonical_bar_position(value).is_none(), "{value}");
    }
}

#[test]
fn annotation_decimal_rules_preserve_finite_prices_and_nonnegative_positions() {
    let decimal = |value: &str| CanonicalDecimal::new(value).unwrap();
    assert_eq!(parse_price(&decimal("-12.25")).unwrap(), -12.25);
    assert_eq!(parse_bar_position(&decimal("12.5")).unwrap(), 12.5);
    assert!(parse_bar_position(&decimal("-1")).is_err());
    assert!(parse_price(&decimal("99999999999999999999999999999999999999")).is_err());
    assert!(
        parse_price(&decimal("79228162514264337593543950335")).is_err(),
        "the f64 round-trip must remain a representable wire decimal"
    );
}

#[test]
fn legacy_input_stays_timestamp_only_and_exact_reference_is_optional() {
    let legacy = serde_json::json!({"anchors": [{"time_unix_ms": 1000, "price": "12"}]});
    assert!(serde_json::from_value::<AnnotationInput>(legacy).is_ok());
    let projected = serde_json::json!({"anchors": [{"bar_position": "12.5", "price": "12"}]});
    let input: ChartAnnotationInput = serde_json::from_value(projected).unwrap();
    assert!(input.chart_reference.is_none());
    assert!(input.anchors[0].time_unix_ms.is_none());
    assert!(
        serde_json::to_value(input)
            .unwrap()
            .get("chart_reference")
            .is_none()
    );
}

#[test]
fn an_omitted_band_is_the_price_band_and_is_never_written() {
    let anchors = serde_json::json!([
        {"bar_position": "1.5", "price": "12"},
        {"bar_position": "4.5", "price": "-3"}
    ]);
    let legacy: ChartAnnotationInput =
        serde_json::from_value(serde_json::json!({"anchors": anchors})).unwrap();
    assert_eq!(legacy.band, AnnotationBand::Price);
    assert!(serde_json::to_value(&legacy).unwrap().get("band").is_none());
    let cvd = serde_json::json!({
        "anchors": anchors,
        "band": {"indicator": {"kind": "native.cvd", "ordinal": 0}},
    });
    let input: ChartAnnotationInput = serde_json::from_value(cvd.clone()).unwrap();
    assert_eq!(
        input.band,
        AnnotationBand::Indicator {
            kind: "native.cvd".to_owned(),
            ordinal: 0
        }
    );
    assert_eq!(serde_json::to_value(&input).unwrap(), cvd, "round trip");
    let explicit = serde_json::json!({"anchors": anchors, "band": "price"});
    let input: ChartAnnotationInput = serde_json::from_value(explicit).unwrap();
    assert!(input.band.is_price());
    let stray = serde_json::json!({
        "anchors": anchors,
        "band": {"indicator": {"kind": "native.cvd", "ordinal": 0, "slot": 4}},
    });
    assert!(serde_json::from_value::<ChartAnnotationInput>(stray).is_err());
}
