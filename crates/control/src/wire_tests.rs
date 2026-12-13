use super::*;

#[test]
fn a_count_is_carried_whole() {
    assert_eq!(WireU64::count(0).get(), 0);
    assert_eq!(WireU64::count(usize::MAX).get(), usize::MAX as u64);
}

#[test]
fn full_range_u64_is_a_decimal_string_on_the_wire() {
    let value = WireU64::new(u64::MAX);
    assert_eq!(
        serde_json::to_string(&value).unwrap(),
        format!("\"{}\"", u64::MAX)
    );
    assert_eq!(
        serde_json::from_str::<WireU64>(&format!("\"{}\"", u64::MAX)).unwrap(),
        value
    );
    assert!(serde_json::from_str::<WireU64>("1").is_err());
}

#[test]
fn decimal_strings_are_canonical() {
    for valid in ["0", "1", "-1", "0.1", "-0.25", "123.456"] {
        assert!(CanonicalDecimal::new(valid).is_ok(), "{valid}");
    }
    for invalid in ["-0", "+1", "01", "1.0", "1.", ".1", "1e3"] {
        assert!(CanonicalDecimal::new(invalid).is_err(), "{invalid}");
    }
}
