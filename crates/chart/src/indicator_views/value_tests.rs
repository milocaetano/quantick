use super::*;
#[test]
fn format_value_drops_decimals_only_at_price_scale() {
    assert_eq!(format_value(1234.5678), "1234.6");
    assert_eq!(format_value(0.12345), "0.12");
    assert_eq!(format_value(-9999.99), "-10000.0");
}
