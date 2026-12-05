//! `orderflow.tape.market_fold.set` through the pane's order-flow config door:
//! the asset's market-closed setting.
use crate::addressed_pane::AddressedPanePort;
use crate::call::parse;
use crate::flow_door::{self, FlowConfigPane};
use crate::wire::tape_market_fold::{TAPE_MARKET_FOLD, TapeMarketFoldInput, TapeMarketFoldResult};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;

pub fn register<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register(
        spec_descriptor::<TapeMarketFoldInput, TapeMarketFoldResult>(&TAPE_MARKET_FOLD),
        set,
    )
}

fn set<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: TapeMarketFoldInput = parse(input)?;
    answer(host.addressed_pane(input.tab_id, input.pane_id)?, input)
}

fn answer<P: FlowConfigPane + ?Sized>(
    pane: &mut P,
    input: TapeMarketFoldInput,
) -> Result<Value, ControlError> {
    let enabled = input.enabled;
    let changed = flow_door::edit(pane, |config| {
        config.live_lane.fold_market_closed = enabled;
    })?;
    crate::call::answer(&input.result(changed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeDoor, FlowPane};
    use serde_json::json;

    /// Repeating a value changes nothing, and a bad input or a pane without
    /// an order-flow view keeps nothing.
    #[test]
    fn the_setting_is_kept_and_a_repeat_says_so() {
        let call = |pane: &mut FlowPane, input: Value| {
            answer(pane, serde_json::from_value(input).map_err(crate::invalid)?)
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
}
