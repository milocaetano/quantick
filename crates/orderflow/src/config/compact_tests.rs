use super::format_quantity_compact;
use rust_decimal::Decimal;

#[test]
fn compact_quantities_drop_the_decimal_from_ten_up() {
    for (quantity, text) in [
        (86_307, "86K"),
        (184_000, "184K"),
        (12_000, "12K"),
        (8_640, "8.6K"),
        (999, "999"),
        (7, "7"),
        (2_500_000, "2.5M"),
    ] {
        assert_eq!(format_quantity_compact(Decimal::from(quantity)), text);
    }
}

#[test]
fn a_quantity_that_rounds_to_a_thousand_takes_the_next_suffix() {
    for (quantity, text) in [
        (999_499, "999K"),
        (999_500, "1M"),
        (999_999, "1M"),
        (999_999_999_i64, "1B"),
        (9_960, "10K"),
    ] {
        assert_eq!(format_quantity_compact(Decimal::from(quantity)), text);
    }
}
