//! The flow pane's view through its order-flow config door, written by
//! `LiveLaneStyle::set_view`: allowed from any view. Beside stands the market's
//! hold down at the default width, as `orderflow.tape.fold.set` open does.
use crate::addressed_pane::AddressedPanePort;
use crate::call::parse;
use crate::flow_door::{self, FlowConfigPane};
use crate::wire::tape_view_set::{TAPE_VIEW_SET, TapeViewSetInput, TapeViewSetResult};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use quantick_orderflow::LaneView;
use serde_json::Value;

pub fn register<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register(
        spec_descriptor::<TapeViewSetInput, TapeViewSetResult>(&TAPE_VIEW_SET),
        set,
    )
}

fn set<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: TapeViewSetInput = parse(input)?;
    answer(host.addressed_pane(input.tab_id, input.pane_id)?, input)
}

fn answer<P: FlowConfigPane + ?Sized>(
    pane: &mut P,
    input: TapeViewSetInput,
) -> Result<Value, ControlError> {
    let view = LaneView::from(input.view);
    let changed = flow_door::edit(pane, |config| {
        config.live_lane.set_view(view);
    })?;
    crate::call::answer(&input.result(changed))
}

use quantick_operability::{Mapping, Source, UiBehaviour};

/// The doors into this family's calls, joined into the UI behaviour matrix by
/// its manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "orderflow.tape.view.set",
    title: "Show the trail and tape, the trail alone or the tape alone",
    reach: "pane header's Trail and Tape switches; Ctrl+Shift+R and Ctrl+Shift+T on a focused flow pane",
    keys: &[
        (Source::Hotkey, "TAPE_VIEW_SHORTCUT"),
        (Source::Hotkey, "TRAIL_VIEW_SHORTCUT"),
    ],
    mapping: Mapping::Capabilities(&["orderflow.tape.view.set"]),
}];

#[cfg(test)]
#[path = "tape_view_set_tests.rs"]
mod tape_view_set_tests;
