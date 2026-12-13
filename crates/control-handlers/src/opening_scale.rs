//! Opening-burst scaling over the pane owner's narrow port. The rule — the
//! candle target needs active tick FLOW bubbles, the tape target needs only
//! an order-flow view — lives here; the port reads that fact and keeps the
//! preference.
use crate::addressed_pane::AddressedPanePort;
use crate::call::parse;
use crate::wire::opening_scale::{
    OPENING_SCALE, OpeningScaleInput, OpeningScaleResult, OpeningScaleTarget,
};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;

/// The opening-scale capability's narrow port on the pane.
pub trait OpeningScalePort {
    /// Whether the pane draws tick FLOW bubbles; refuses a pane without an
    /// order-flow view.
    fn tick_flow_active(&self) -> Result<bool, ControlError>;
    /// Keep `ignore` as `target`'s preference; answers whether it changed.
    fn set_opening_scale(
        &mut self,
        target: OpeningScaleTarget,
        ignore: bool,
    ) -> Result<bool, ControlError>;
}

pub fn register<H: AddressedPanePort<Pane: OpeningScalePort> + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register(
        spec_descriptor::<OpeningScaleInput, OpeningScaleResult>(&OPENING_SCALE),
        set,
    )
}

fn set<H: AddressedPanePort<Pane: OpeningScalePort> + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: OpeningScaleInput = parse(input)?;
    answer(host.addressed_pane(input.tab_id, input.pane_id)?, input)
}

fn answer<P: OpeningScalePort + ?Sized>(
    pane: &mut P,
    input: OpeningScaleInput,
) -> Result<Value, ControlError> {
    if input.target == OpeningScaleTarget::Candle && !pane.tick_flow_active()? {
        return Err(crate::invalid(
            "regional opening scale requires active tick FLOW bubbles",
        ));
    }
    let ignore = input.ignore_opening_burst_in_scale;
    let changed = pane.set_opening_scale(input.target, ignore)?;
    crate::call::answer(&input.result(changed))
}

use quantick_operability::{Mapping, Source, UiBehaviour};

/// The doors into this family's calls, joined into the UI behaviour matrix by
/// its manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "orderflow.tape.opening_scale.set",
    title: "Choose whether the first recorded burst sets Tape or FLOW region size references",
    reach: "Bubbles settings for Tape; tick FLOW chart layers, Bubbles, Ignore first recorded burst in regional scale for the independent pane preference",
    keys: &[(
        Source::Authored,
        "opening-scale preferences are checkboxes inside the volume-dot settings and the tick FLOW Bubbles layer menu",
    )],
    mapping: Mapping::Capabilities(&["orderflow.tape.opening_scale.set"]),
}];

#[cfg(test)]
#[path = "opening_scale_tests.rs"]
mod opening_scale_tests;
