use super::*;

/// A pinned clock is what this thread reads, and releasing it reads the
/// real one again: the frame tests' settled time rests on both.
#[test]
fn a_pinned_wall_clock_is_read_until_released() {
    pin_wall_clock(Some(42));
    assert_eq!(wall_clock_ms(), 42);
    assert_eq!(test_now().wall_ms, 42);
    pin_wall_clock(None);
    assert!(wall_clock_ms() > 42);
}
