use super::*;
#[test]
fn direction_latches_until_a_new_press_and_small_travel_is_not_a_pan() {
    let mut drag = TapeDrag::default();
    assert!(!drag.moves_time(None, [100.0, 0.0]));
    assert!(!drag.moves_time(Some(1.0), [5.0, 0.0]));
    assert!(!drag.moves_time(Some(1.0), [1.0, 8.0]));
    assert!(!drag.moves_time(Some(1.0), [100.0, 9.0]));
    assert!(drag.moves_time(Some(2.0), [8.0, 1.0]));
    assert!(drag.moves_time(Some(2.0), [1.0, 100.0]));
    assert!(!drag.moves_time(Some(3.0), [6.0, 6.0]));
}
