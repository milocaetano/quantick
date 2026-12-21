//! `orderflow.tape.fold.set` through the pane's order-flow config door: the
//! view by the side it closes, written by `LiveLaneStyle::set_fold`. Every word
//! is allowed from every view, and repeating one changes nothing.
use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::flow_door::{self, FlowConfigPane};
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::tape_fold::{TAPE_FOLD, TapeFoldInput, TapeFoldResult};
use quantick_orderflow::LaneFold;

pub fn register<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<TapeFold, H, A>(registry)?;
    crate::tape_market_fold::register(registry)
}

/// `orderflow.tape.fold.set`: the call, run on the addressed pane.
pub struct TapeFold;

impl<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized> Call<H> for TapeFold {
    type Input = TapeFoldInput;
    type Answer = TapeFoldResult;
    const SPEC: CallSpec = CallSpec::traced(TAPE_FOLD);

    fn run<A: JournalAccess>(
        input: TapeFoldInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<TapeFoldResult, ControlError> {
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        apply_pane(pane, input)
    }
}

fn apply_pane<P: FlowConfigPane + ?Sized>(
    pane: &mut P,
    input: TapeFoldInput,
) -> Result<TapeFoldResult, ControlError> {
    let fold = LaneFold::from(input.fold);
    let changed = flow_door::edit(pane, |config| {
        config.live_lane.set_fold(fold);
    })?;
    Ok(input.result(changed))
}

use quantick_operability::{Mapping, Source, UiBehaviour};
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "orderflow.tape.fold.set",
    title: "Close the candles or the tape to a rail, or bring it back",
    reach: "drag the tape lane's divider to the left or right edge of the pane; click or drag the rail either single view keeps",
    keys: &[(
        Source::Authored,
        "the tape lane's divider and rail the pane handles directly",
    )],
    mapping: Mapping::Capabilities(&["orderflow.tape.fold.set"]),
}];

#[cfg(test)]
#[path = "tape_fold_tests.rs"]
mod tape_fold_tests;
