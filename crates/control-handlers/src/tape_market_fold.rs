//! `orderflow.tape.market_fold.set` through the pane's order-flow config door:
//! the asset's market-closed setting.
use crate::addressed_pane::AddressedPanePort;
use crate::call::{register_typed, run_addressed_pane};
use crate::flow_door::{self, FlowConfigPane};
use quantick_control::{envelope::ActorContext, error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::tape_market_fold::{
    TAPE_MARKET_FOLD, TapeMarketFoldInput, TapeMarketFoldResult,
};
use serde_json::Value;

pub fn register<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    register_typed::<TapeMarketFoldInput, TapeMarketFoldResult, _, _>(
        registry,
        &TAPE_MARKET_FOLD,
        set,
    )
}

fn set<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    run_addressed_pane(
        host,
        input,
        |parsed: &TapeMarketFoldInput| Ok((parsed.tab_id, parsed.pane_id, ())),
        |pane, input, ()| apply_pane(pane, input),
    )
}

fn apply_pane<P: FlowConfigPane + ?Sized>(
    pane: &mut P,
    input: TapeMarketFoldInput,
) -> Result<TapeMarketFoldResult, ControlError> {
    let enabled = input.enabled;
    let changed = flow_door::edit(pane, |config| {
        config.live_lane.fold_market_closed = enabled;
    })?;
    Ok(input.result(changed))
}

use quantick_operability::{Mapping, Source, UiBehaviour};
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "orderflow.tape.market_fold.set",
    title: "Fold the tape while the market is closed",
    reach: "the checkbox in the tape section of the Bubbles settings",
    keys: &[(
        Source::Authored,
        "the per-asset checkbox in the Bubbles settings is not a pane header control",
    )],
    mapping: Mapping::Capabilities(&["orderflow.tape.market_fold.set"]),
}];

#[cfg(test)]
#[path = "tape_market_fold_tests.rs"]
mod tape_market_fold_tests;
