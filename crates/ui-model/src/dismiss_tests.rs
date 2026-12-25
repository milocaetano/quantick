use super::*;

/// Two windows, `2` in front of `1`, both shown on passes 1 and 2.
fn two() -> (EscapeStack, [u64; 2]) {
    let mut stack = EscapeStack::default();
    let order = [1, 2];
    for window in order {
        stack.claim(window, 1, false, &order);
    }
    (stack, order)
}

#[test]
fn only_the_front_window_takes_escape_whichever_reads_first() {
    let (mut stack, order) = two();
    assert!(!stack.claim(1, 2, false, &order));
    assert!(stack.claim(2, 2, false, &order));
    assert!(!stack.claim(2, 3, false, &[2, 1]), "raising the other wins");
    assert!(stack.claim(1, 3, false, &[2, 1]));
}

#[test]
fn a_closed_window_stops_holding_escape_after_one_pass() {
    let (mut stack, order) = two();
    assert!(!stack.claim(1, 2, false, &order), "2 may still paint");
    assert!(stack.claim(1, 3, false, &order));
    assert!(stack.held(4));
    assert!(!stack.held(5), "nothing left on screen");
}

#[test]
fn a_window_not_yet_in_the_order_is_in_front() {
    let (mut stack, order) = two();
    assert!(stack.claim(7, 2, false, &order));
    assert!(!stack.claim(2, 2, false, &order));
}

#[test]
fn a_dropdown_keeps_escape_on_its_pass_and_the_one_that_closes_it() {
    let mut stack = EscapeStack::default();
    assert!(!stack.claim(1, 1, true, &[1]));
    assert!(!stack.claim(1, 2, false, &[1]));
    assert!(stack.claim(1, 3, false, &[1]));
}
