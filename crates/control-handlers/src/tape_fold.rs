//! `orderflow.tape.fold.set` through the pane's order-flow config door: the
//! view by the side it closes, written by `LiveLaneStyle::set_fold`. Every word
//! is allowed from every view, and repeating one changes nothing.
use crate::addressed_pane::AddressedPanePort;
use crate::call::parse;
use crate::flow_door::{self, FlowConfigPane};
use crate::wire::tape_fold::{TAPE_FOLD, TapeFoldInput, TapeFoldResult};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use quantick_orderflow::LaneFold;
use serde_json::Value;

pub fn register<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register(
        spec_descriptor::<TapeFoldInput, TapeFoldResult>(&TAPE_FOLD),
        set,
    )?;
    crate::tape_market_fold::register(registry)
}

fn set<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: TapeFoldInput = parse(input)?;
    answer(host.addressed_pane(input.tab_id, input.pane_id)?, input)
}

fn answer<P: FlowConfigPane + ?Sized>(
    pane: &mut P,
    input: TapeFoldInput,
) -> Result<Value, ControlError> {
    let fold = LaneFold::from(input.fold);
    let changed = flow_door::edit(pane, |config| {
        config.live_lane.set_fold(fold);
    })?;
    crate::call::answer(&input.result(changed))
}

use quantick_operability::{Mapping, Source, UiBehaviour};

/// The doors into this family's calls, joined into the UI behaviour matrix by
/// its manifest row.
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
