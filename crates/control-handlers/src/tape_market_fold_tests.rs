use super::*;
use crate::test_support::FakeDoor;
use serde_json::Value;
use serde_json::json;

/// Repeating a value changes nothing, and a bad input or a pane without
/// an order-flow view keeps nothing.
#[test]
fn the_setting_is_kept_and_a_repeat_says_so() {
    let call = |door: Option<&mut dyn ConfigDoor>, input: Value| {
        crate::call::answer(&apply(
            door,
            serde_json::from_value(input).map_err(crate::invalid)?,
        )?)
    };
    let input = json!({"tab_id": "1", "pane_id": "0", "enabled": false});
    let mut door = FakeDoor::default();
    door.config.live_lane.fold_market_closed = true;
    let first = call(Some(&mut door), input.clone()).expect("kept");
    assert_eq!(first["changed"], true);
    assert!(!door.config.live_lane.fold_market_closed);
    let again = call(Some(&mut door), input.clone()).expect("kept");
    assert_eq!(again["changed"], false);
    let bad = json!({"tab_id": "1", "pane_id": "0"});
    assert!(call(Some(&mut door), bad).is_err());
    assert_eq!(door.commits, 1);
    assert!(call(None, input).is_err());
}
