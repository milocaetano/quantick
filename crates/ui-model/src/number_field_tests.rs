use super::*;
use crate::indicator_settings::NumericInput;

#[test]
fn only_text_that_differs_from_the_shown_one_is_read() {
    let shown = ShownNumber::default();
    assert_eq!(shown.show("0.1235".to_owned()), "0.1235");
    for (typed, read) in [
        ("0.1235", None),
        ("0.123", Some(0.123)),
        ("0.123456", Some(0.123456)),
        (" 1 000 ", Some(1000.0)),
        ("\u{2212}2", Some(-2.0)),
        ("", None),
        ("abc", None),
    ] {
        assert_eq!(shown.typed(typed), read, "typed {typed:?}");
    }
}

#[test]
fn a_stepped_value_loses_the_tail_of_its_grid() {
    for (value, lo, step, kept) in [
        (6.0 * 0.1, 0.0, 0.1, 0.6),
        (7.0 * 0.1, 0.0, 0.1, 0.7),
        (0.05 + 2.0 * 0.1, 0.05, 0.1, 0.25),
        (0.123456 + 0.1, 0.123456, 0.1, 0.223456),
        (-1.0 + 6.0 * 0.1, -1.0, 0.1, -0.4),
        (30.0, 0.0, 5.0, 30.0),
    ] {
        assert_eq!(on_decimal_step(value, lo, step), kept, "{lo} + k * {step}");
    }
}

#[test]
fn only_a_value_the_widget_moved_on_a_step_is_rounded() {
    let tail = 6.0 * 0.1;
    for (now, before, step, kept) in [
        (tail, 0.1, Some(0.1), 0.6),
        (tail, tail, Some(0.1), tail),
        (tail, 0.1, None, tail),
    ] {
        let value = now.kept_on_step(before, 0.0, step);
        assert_eq!(value, kept, "{before} to {now}, step {step:?}");
    }
    assert_eq!(
        7_i64.kept_on_step(1, 0, Some(2.0)),
        7,
        "an integer is exact"
    );
}
