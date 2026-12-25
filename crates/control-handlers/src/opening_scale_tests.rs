use super::*;
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;
use serde_json::json;

#[derive(Default)]
struct Pane {
    flow: bool,
    kept: [bool; 2],
    sets: usize,
}

impl OpeningScalePort for Pane {
    fn tick_flow_active(&self) -> Result<bool, ControlError> {
        Ok(self.flow)
    }
    fn set_opening_scale(
        &mut self,
        target: OpeningScaleTarget,
        ignore: bool,
    ) -> Result<bool, ControlError> {
        self.sets += 1;
        let slot = &mut self.kept[usize::from(target == OpeningScaleTarget::Candle)];
        let changed = *slot != ignore;
        *slot = ignore;
        Ok(changed)
    }
}

fn call(pane: &mut Pane, target: &str, ignore: bool) -> Result<Value, ControlError> {
    let input = json!({"tab_id": "1", "pane_id": "0", "target": target,
        "ignore_opening_burst_in_scale": ignore});
    crate::call::answer(&apply_pane(
        pane,
        serde_json::from_value(input).map_err(crate::invalid)?,
    )?)
}

/// The candle target is refused before anything is kept unless tick FLOW
/// bubbles draw; the tape target never asks.
#[test]
fn the_candle_target_needs_tick_flow_and_the_tape_target_does_not() {
    let mut pane = Pane::default();
    assert!(call(&mut pane, "candle", true).is_err());
    assert_eq!(pane.sets, 0);
    let tape = call(&mut pane, "tape", true).unwrap();
    assert_eq!(
        (tape["target"].clone(), tape["changed"].clone()),
        (json!("tape"), json!(true))
    );
    assert_eq!(call(&mut pane, "tape", true).unwrap()["changed"], false);
    pane.flow = true;
    assert_eq!(call(&mut pane, "candle", true).unwrap()["changed"], true);
    assert_eq!(pane.kept, [true, true]);
}

/// A call naming no target sets the tape's preference and answers the
/// value it asked for; the preference is saved.
#[test]
fn no_target_means_the_tape_and_the_answer_echoes_the_preference() {
    assert_eq!(
        spec_descriptor::<OpeningScaleInput, OpeningScaleResult>(&OPENING_SCALE).persistence,
        quantick_control::registry::EffectPersistence::Durable
    );
    let mut pane = Pane::default();
    let set = |pane: &mut Pane, ignore: bool| {
        let input = json!({"tab_id": "1", "pane_id": "0",
            "ignore_opening_burst_in_scale": ignore});
        crate::call::answer(&apply_pane(pane, serde_json::from_value(input).unwrap()).unwrap())
            .unwrap()
    };
    let on = set(&mut pane, true);
    assert_eq!(
        (&on["target"], &on["ignore_opening_burst_in_scale"]),
        (&json!("tape"), &json!(true))
    );
    assert_eq!(pane.kept, [true, false], "only the tape's preference");
    let off = set(&mut pane, false);
    assert_eq!(off["ignore_opening_burst_in_scale"], false);
}
