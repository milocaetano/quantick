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

use quantick_operability::{Mapping, Source, UiBehaviour};

/// The doors into this family's calls, joined into the UI behaviour matrix by
/// its manifest row.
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
