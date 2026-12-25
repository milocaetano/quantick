//! `orderflow.tape.view.set` through a fake config door: from any view,
//! "changed" is what `LiveLaneStyle::set_view` answers, and a refused call
//! keeps nothing.

use super::*;
use crate::test_support::{FakeDoor, FlowPane, lane_starts};
use quantick_control_host::authority::spec_descriptor;
use quantick_control_wire::tape_view_set::{TapeView, TapeViewSetResult};
use serde_json::Value;
use serde_json::json;

fn call(pane: &mut FlowPane, view: Value) -> Result<Value, ControlError> {
    let input = json!({"tab_id": "1", "pane_id": "0", "view": view});
    crate::call::answer(&apply_pane(
        pane,
        serde_json::from_value(input).map_err(crate::invalid)?,
    )?)
}

const VIEWS: [(&str, TapeView); 3] = [
    ("beside", TapeView::Beside),
    ("candles", TapeView::Candles),
    ("tape", TapeView::Tape),
];

/// Every view is reachable from every lane, held or not, and the call's
/// "changed" and the config it leaves are the lane's own `set_view`, on the
/// first call and on a repeat.
#[test]
fn a_view_is_allowed_from_any_view_and_changed_is_the_lanes_answer() {
    for start in lane_starts() {
        for (word, to) in VIEWS {
            let lane = &start.config.live_lane;
            let row = format!("{:?} held {} -> {word}", lane.view(), lane.market_held());
            let mut lane = lane.clone();
            let mut pane = FlowPane::with(FakeDoor {
                config: start.config.clone(),
                commits: 0,
            });
            for round in ["first", "repeat"] {
                let expected = lane.set_view(to.into());
                let answer = call(&mut pane, json!(word)).unwrap();
                assert_eq!(answer["view"], word, "{row}");
                assert_eq!(answer["changed"], expected, "{row}, {round}");
                assert_eq!(pane.door_mut().config.live_lane, lane, "{row}, {round}");
            }
            assert_eq!(lane.view(), LaneView::from(to), "{row}");
        }
    }
    assert!(
        spec_descriptor::<TapeViewSetInput, TapeViewSetResult>(&TAPE_VIEW_SET)
            .preconditions
            .is_empty()
    );
}

/// Malformed input reaches no config, and a pane without an order-flow view is
/// refused.
#[test]
fn what_cannot_be_applied_is_refused() {
    let mut on = FlowPane::with(FakeDoor::default());
    for bad in [json!("left"), json!("open"), json!(1), Value::Null] {
        assert!(call(&mut on, bad).is_err());
    }
    assert_eq!(on.door_mut().commits, 0);
    let refused = call(&mut FlowPane::default(), json!("tape")).unwrap_err();
    assert_eq!(refused, crate::flow_door::no_view());
}
