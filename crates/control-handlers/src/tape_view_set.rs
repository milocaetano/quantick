//! The flow pane's view through its order-flow config door, written by
//! `LiveLaneStyle::set_view`: allowed from any view. Beside stands the market's
//! hold down; it arrives at the default width, or a dragged-shut side's own.
use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::flow_door;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::tape_view_set::{TAPE_VIEW_SET, TapeViewSetInput, TapeViewSetResult};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_orderflow::{ConfigDoor, LaneView};
use quantick_session::pane_stack::StackPane;

pub fn register<
    H: AddressedPanePort<Pane: StackPane<Flow: ConfigDoor>> + ?Sized,
    A: JournalAccess,
>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<TapeViewSet, H, A>(registry)
}

/// `tape_view_set`: the call, run on the addressed pane.
pub struct TapeViewSet;

impl<H: AddressedPanePort<Pane: StackPane<Flow: ConfigDoor>> + ?Sized> Call<H> for TapeViewSet {
    type Input = TapeViewSetInput;
    type Answer = TapeViewSetResult;
    const SPEC: CallSpec = CallSpec::traced(TAPE_VIEW_SET);

    fn run<A: JournalAccess>(
        input: TapeViewSetInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<TapeViewSetResult, ControlError> {
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        apply(flow_door::of(pane), input)
    }
}

fn apply(
    door: Option<&mut dyn ConfigDoor>,
    input: TapeViewSetInput,
) -> Result<TapeViewSetResult, ControlError> {
    let view = LaneView::from(input.view);
    let changed = flow_door::edit(door, |config| {
        config.live_lane.set_view(view);
    })?;
    Ok(input.result(changed))
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "orderflow.tape.view.set",
        title: "Show the trail and tape, the trail alone or the tape alone",
        keys: &[
            (Source::Hotkey, "TAPE_VIEW_SHORTCUT"),
            (Source::Hotkey, "TRAIL_VIEW_SHORTCUT"),
        ],
        mapping: Mapping::Capabilities(&["orderflow.tape.view.set"]),
    },
    UiBehaviour {
        id: "chart.tape.pan",
        title: "Drag the tape beside the candles through time and price",
        keys: &[],
        mapping: Mapping::Capabilities(&["chart.tape_view.set", "chart.price_axis.set"]),
    },
    UiBehaviour {
        id: "chart.tape.window",
        title: "Choose how much market time the tape shows",
        keys: &[],
        mapping: Mapping::Capabilities(&["chart.tape_view.set"]),
    },
];

#[cfg(test)]
#[path = "tape_view_set_tests.rs"]
mod tape_view_set_tests;
