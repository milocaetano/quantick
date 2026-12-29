//! `orderflow.tape.market_fold.set` through the pane's order-flow config door:
//! the asset's market-closed setting.
use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::flow_door;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::tape_market_fold::{
    TAPE_MARKET_FOLD, TapeMarketFoldInput, TapeMarketFoldResult,
};
use quantick_orderflow::ConfigDoor;
use quantick_session::pane_stack::StackPane;

pub fn register<
    H: AddressedPanePort<Pane: StackPane<Flow: ConfigDoor>> + ?Sized,
    A: JournalAccess,
>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<TapeMarketFold, H, A>(registry)
}

/// `tape_market_fold`: the call, run on the addressed pane.
pub struct TapeMarketFold;

impl<H: AddressedPanePort<Pane: StackPane<Flow: ConfigDoor>> + ?Sized> Call<H> for TapeMarketFold {
    type Input = TapeMarketFoldInput;
    type Answer = TapeMarketFoldResult;
    const SPEC: CallSpec = CallSpec::traced(TAPE_MARKET_FOLD);

    fn run<A: JournalAccess>(
        input: TapeMarketFoldInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<TapeMarketFoldResult, ControlError> {
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        apply(flow_door::of(pane), input)
    }
}

fn apply(
    door: Option<&mut dyn ConfigDoor>,
    input: TapeMarketFoldInput,
) -> Result<TapeMarketFoldResult, ControlError> {
    let enabled = input.enabled;
    let changed = flow_door::edit(door, |config| {
        config.live_lane.fold_market_closed = enabled;
    })?;
    Ok(input.result(changed))
}

#[cfg(test)]
#[path = "tape_market_fold_tests.rs"]
mod tape_market_fold_tests;
