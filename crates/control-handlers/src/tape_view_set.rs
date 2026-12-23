//! The flow pane's view through its order-flow config door, written by
//! `LiveLaneStyle::set_view`: allowed from any view. Beside stands the market's
//! hold down at the default width, as `orderflow.tape.fold.set` open does.
use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::flow_door::{self, FlowConfigPane};
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::tape_view_set::{TAPE_VIEW_SET, TapeViewSetInput, TapeViewSetResult};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_orderflow::LaneView;

pub fn register<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<TapeViewSet, H, A>(registry)
}

/// `tape_view_set`: the call, run on the addressed pane.
pub struct TapeViewSet;

impl<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized> Call<H> for TapeViewSet {
    type Input = TapeViewSetInput;
    type Answer = TapeViewSetResult;
    const SPEC: CallSpec = CallSpec::traced(TAPE_VIEW_SET);

    fn run<A: JournalAccess>(
        input: TapeViewSetInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<TapeViewSetResult, ControlError> {
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        apply_pane(pane, input)
    }
}

fn apply_pane<P: FlowConfigPane + ?Sized>(
    pane: &mut P,
    input: TapeViewSetInput,
) -> Result<TapeViewSetResult, ControlError> {
    let view = LaneView::from(input.view);
    let changed = flow_door::edit(pane, |config| {
        config.live_lane.set_view(view);
    })?;
    Ok(input.result(changed))
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "orderflow.tape.view.set",
        title: "Show the trail and tape, the trail alone or the tape alone",
        reach: "pane header's Trail and Tape switches; Order flow settings, Show Trail; Ctrl+Shift+R and Ctrl+Shift+T on a focused flow pane",
        keys: &[
            (Source::Hotkey, "TAPE_VIEW_SHORTCUT"),
            (Source::Hotkey, "TRAIL_VIEW_SHORTCUT"),
        ],
        mapping: Mapping::Capabilities(&["orderflow.tape.view.set"]),
    },
    UiBehaviour {
        id: "chart.tape.pan",
        title: "Drag the tape beside the candles through time and price",
        reach: "primary or middle drag over the native tape; double-click it, or click the \"» live\" chip on its time strip, to return to live",
        keys: &[(
            Source::Authored,
            "a pointer drag over the tape the canvas handles directly; no registry names it",
        )],
        mapping: Mapping::Capabilities(&["chart.tape_view.set", "chart.price_axis.set"]),
    },
    UiBehaviour {
        id: "chart.tape.zoom",
        title: "Zoom the tape's time window in or out",
        reach: "wheel over the native tape; drag or wheel on its time strip; its window menu",
        keys: &[(
            Source::Authored,
            "a wheel over the tape and its time strip the canvas handles directly",
        )],
        mapping: Mapping::Capabilities(&["chart.tape_view.set"]),
    },
    UiBehaviour {
        id: "chart.tape.window",
        title: "Choose how much market time the tape shows",
        reach: "the window selector in the tape's header and its window menu, both the call with `file` set",
        keys: &[(
            Source::Authored,
            "a selector in the tape's header the canvas handles directly; no key names it. A pick files the window as the asset's, which is `chart.tape_view.set` with `file`; without `file` the call navigates as the wheel does",
        )],
        mapping: Mapping::Capabilities(&["chart.tape_view.set"]),
    },
];

#[cfg(test)]
#[path = "tape_view_set_tests.rs"]
mod tape_view_set_tests;
