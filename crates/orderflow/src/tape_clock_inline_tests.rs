use super::*;

const HOLD: TapeHold = TapeHold {
    last_print_ms: 100_000,
    window_ms: 15_000,
};

#[test]
fn the_window_runs_on_until_the_print_has_walked_its_share_then_stops() {
    assert_eq!(HOLD.cap_ms(), 106_750);
    assert_eq!(HOLD.window_end_ms(100_000), 100_000);
    assert_eq!(HOLD.window_end_ms(106_749), 106_749);
    assert_eq!(HOLD.window_end_ms(106_750), 106_750);
    assert_eq!(HOLD.window_end_ms(160_000), 106_750, "a minute on");
}

#[test]
fn the_print_stands_at_fifty_five_percent_of_the_held_window() {
    for window_ms in [1_000, 15_000, 60_000, 299] {
        let hold = TapeHold {
            last_print_ms: 5_000,
            window_ms,
        };
        let start = hold.cap_ms() - window_ms;
        let at = (5_000 - start) as f64 / window_ms as f64;
        assert!((at - 0.55).abs() < 0.01, "{window_ms}: {at}");
    }
}

#[test]
fn a_degenerate_window_holds_at_the_print_and_an_extreme_one_does_not_wrap() {
    let empty = TapeHold {
        last_print_ms: 5_000,
        window_ms: -1,
    };
    assert_eq!(empty.cap_ms(), 5_000);
    let huge = TapeHold {
        last_print_ms: i64::MAX - 1,
        window_ms: i64::MAX,
    };
    assert_eq!(huge.cap_ms(), i64::MAX);
}
