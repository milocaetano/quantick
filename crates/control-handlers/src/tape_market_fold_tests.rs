use super::*;
use crate::test_support::{FakeDoor, FlowPane};
use serde_json::Value;
use serde_json::json;

/// Repeating a value changes nothing, and a bad input or a pane without
/// an order-flow view keeps nothing.
#[test]
fn the_setting_is_kept_and_a_repeat_says_so() {
    let call = |pane: &mut FlowPane, input: Value| {
        crate::call::answer(&apply_pane(
            pane,
            serde_json::from_value(input).map_err(crate::invalid)?,
        )?)
    };
    let input = json!({"tab_id": "1", "pane_id": "0", "enabled": false});
    let mut pane = FlowPane::with(FakeDoor::default());
    pane.door_mut().config.live_lane.fold_market_closed = true;
    let first = call(&mut pane, input.clone()).expect("kept");
    assert_eq!(first["changed"], true);
    assert!(!pane.door_mut().config.live_lane.fold_market_closed);
    let again = call(&mut pane, input.clone()).expect("kept");
    assert_eq!(again["changed"], false);
    let bad = json!({"tab_id": "1", "pane_id": "0"});
    assert!(call(&mut pane, bad).is_err());
    assert_eq!(pane.door_mut().commits, 1);
    assert!(call(&mut FlowPane::default(), input).is_err());
}
