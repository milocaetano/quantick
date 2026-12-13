use super::*;

#[test]
fn wrappers_agree_with_known_values() {
    assert_eq!(pow(2.0, 10.0), 1024.0);
    assert_eq!(exp(0.0), 1.0);
    assert_eq!(ln(1.0), 0.0);
    assert_eq!(log10(1000.0), 3.0);
}

#[test]
fn nan_propagates() {
    assert!(pow(f64::NAN, 2.0).is_nan());
    assert!(exp(f64::NAN).is_nan());
    assert!(ln(f64::NAN).is_nan());
    assert!(log10(f64::NAN).is_nan());
}

#[test]
fn domain_errors_are_nan_not_panics() {
    assert!(ln(-1.0).is_nan());
    assert!(log10(-1.0).is_nan());
}
