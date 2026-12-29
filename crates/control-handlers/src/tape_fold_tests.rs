//! `orderflow.tape.fold.set` through a fake config door: every word is allowed,
//! a repeat says so, "changed" is what `LiveLaneStyle::set_fold` answers, and
//! what cannot be read keeps nothing.

use super::*;
use crate::test_support::{FakeDoor, lane_starts};
use quantick_control_host::authority::spec_descriptor;
use quantick_control_wire::tape_fold::{TapeFold, TapeFoldResult};
use serde_json::Value;
use serde_json::json;

const FOLDS: [(&str, TapeFold); 3] = [
    ("candles", TapeFold::Candles),
    ("tape", TapeFold::Tape),
    ("open", TapeFold::Open),
];

fn call(door: Option<&mut dyn ConfigDoor>, fold: Value) -> Result<Value, ControlError> {
    let input = json!({"tab_id": "1", "pane_id": "0", "fold": fold});
    crate::call::answer(&apply(
        door,
        serde_json::from_value(input).map_err(crate::invalid)?,
    )?)
}

/// Every word goes through from every view, and repeating one changes nothing.
#[test]
fn every_word_is_allowed_and_a_repeat_says_so() {
    let mut door = FakeDoor::default();
    for (word, fold) in FOLDS {
        let first = call(Some(&mut door), json!(word)).unwrap();
        assert_eq!(first["fold"], word);
        assert_eq!(first["changed"], true, "{word}");
        let view = door.config.live_lane.view();
        assert_eq!(view, LaneFold::from(fold).view(), "{word}");
        assert_eq!(
            call(Some(&mut door), json!(word)).unwrap()["changed"],
            false
        );
    }
    assert!(
        spec_descriptor::<TapeFoldInput, TapeFoldResult>(&TAPE_FOLD)
            .preconditions
            .is_empty(),
        "the state is one"
    );
}

/// From every lane, held or not, the call's "changed" and the config it leaves
/// are the lane's own `set_fold`, on the first call and on a repeat.
#[test]
fn changed_is_the_lanes_own_answer() {
    for start in lane_starts() {
        for (word, fold) in FOLDS {
            let lane = &start.config.live_lane;
            let row = format!("{:?} held {} -> {word}", lane.view(), lane.market_held());
            let mut lane = start.config.live_lane.clone();
            let mut door = FakeDoor {
                config: start.config.clone(),
                commits: 0,
            };
            for round in ["first", "repeat"] {
                let expected = lane.set_fold(fold.into());
                let changed = call(Some(&mut door), json!(word)).unwrap()["changed"].clone();
                assert_eq!(changed, expected, "{row}, {round}");
                assert_eq!(door.config.live_lane, lane, "{row}, {round}");
            }
        }
    }
}

/// Malformed input reaches no config, and a pane without an order-flow view is
/// refused.
#[test]
fn what_is_refused_keeps_nothing() {
    let mut good = FakeDoor::default();
    for bad in [json!("left"), json!(1), Value::Null] {
        assert!(call(Some(&mut good), bad).is_err());
    }
    assert_eq!(good.commits, 0);
    let refused = call(None, json!("open")).unwrap_err();
    assert_eq!(refused, crate::flow_door::no_view());
}
