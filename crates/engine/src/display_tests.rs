use super::*;

#[test]
fn decimals_carry_at_most_two_places() {
    let third = Decimal::from(4) / Decimal::from(3);
    assert_eq!(display_decimal(third), "1.33");
    assert_eq!(display_decimal(Decimal::new(510, 2)), "5.1");
    assert_eq!(display_decimal(Decimal::from(12)), "12");
    assert_eq!(display_decimal(Decimal::ZERO), "0");
    assert_eq!(display_decimal(Decimal::new(-2345, 3)), "-2.34");
}

#[test]
fn a_small_non_zero_decimal_is_never_painted_as_zero() {
    assert_eq!(display_decimal(Decimal::new(4, 3)), "0.004");
    assert_eq!(display_decimal(Decimal::new(12_345, 8)), "0.00012");
    assert_eq!(display_decimal(Decimal::new(-5, 3)), "-0.005");
}

#[test]
fn floats_carry_at_most_two_places() {
    assert_eq!(display_f64(4.0 / 3.0), "1.33");
    assert_eq!(display_f64(5.10), "5.1");
    assert_eq!(display_f64(12.0), "12");
    assert_eq!(display_f64(1500.0), "1500");
    assert_eq!(display_f64(0.0), "0");
    assert_eq!(display_f64(-0.0), "0");
    assert_eq!(display_f64(f64::NAN), "NaN");
}

#[test]
fn a_small_non_zero_float_is_never_painted_as_zero() {
    assert_eq!(display_f64(0.004), "0.004");
    assert_eq!(display_f64(0.000_123_4), "0.00012");
    assert_eq!(display_f64(-0.001), "-0.001");
    assert_eq!(display_f64(1e-15), "0");
}

#[test]
fn signed_moves_carry_their_sign() {
    assert_eq!(display_signed_f64(0.5), "+0.5");
    assert_eq!(display_signed_f64(-0.001), "-0.001");
    assert_eq!(display_signed_f64(0.0), "0");
}
