//! `chart.price_axis.flip_on_drag.set`: whether the addressed pane's
//! price-axis drag may flip the chart, over the pane's axis port
//! ([`crate::axis_pane::AxisPane`]) the menu row's choice also reaches.
//!
//! A display choice with no market-data side effect, docked outside every
//! replay: a replay's control trace never re-runs it.
//!
//! Rate class: a human or an agent changing a preference. Never per trade.
use crate::addressed_pane::AddressedPanePort;
use crate::axis_pane::AxisPane;
use crate::call::{answer, parse};
use crate::wire::price_axis_flip::{PRICE_AXIS_FLIP, PriceAxisFlipInput, PriceAxisFlipResult};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;

/// Dock `chart.price_axis.flip_on_drag.set`.
///
/// # Errors
/// A capability already docked.
pub fn register<H: AddressedPanePort<Pane: AxisPane> + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register_outside_replay(
        spec_descriptor::<PriceAxisFlipInput, PriceAxisFlipResult>(&PRICE_AXIS_FLIP),
        set,
    )
}

fn set<H: AddressedPanePort<Pane: AxisPane> + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: PriceAxisFlipInput = parse(input)?;
    let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
    let changed = pane.switch_flip_on_drag(input.on);
    answer(&input.result(changed))
}

#[cfg(test)]
#[path = "price_axis_flip_tests.rs"]
mod tests;
