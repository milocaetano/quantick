//! `chart.price_axis.set` and `chart.tape_view.set`: named price and tape
//! framing on the addressed pane ([`crate::axis_pane::AxisPane`]), over the
//! same pane state as their gestures.
use crate::call::{answer, parse};
use crate::wire::price_axis::{PriceAxisInput, PriceAxisResult};
use crate::wire::tape_view::{TapeViewInput, TapeViewResult};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;

use crate::addressed_pane::AddressedPanePort;
use crate::axis_pane::AxisPane;
use crate::invalid;
use quantick_control_host::actions::ActionRegistry;

const NO_NATIVE_TAPE: &str = "the pane draws no native tape";

/// Dock `chart.price_axis.set` and `chart.tape_view.set`.
///
/// # Errors
/// A capability already docked.
pub fn register<H: AddressedPanePort<Pane: AxisPane> + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register(
        spec_descriptor::<
            crate::wire::price_axis::PriceAxisInput,
            crate::wire::price_axis::PriceAxisResult,
        >(&crate::wire::price_axis::PRICE_AXIS),
        set_price,
    )?;
    registry.register(
        spec_descriptor::<
            crate::wire::tape_view::TapeViewInput,
            crate::wire::tape_view::TapeViewResult,
        >(&crate::wire::tape_view::TAPE_VIEW),
        set_tape,
    )
}

fn set_price<H: AddressedPanePort<Pane: AxisPane> + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let input: PriceAxisInput = parse(&value)?;
    let range = input.mode.range()?;
    let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
    match range {
        Some((low, high)) => pane.frame_price_range(low, high),
        None => pane.fit_prices(),
    }
    answer(&PriceAxisResult {
        tab_id: input.tab_id,
        pane_id: input.pane_id,
        viewport: pane.framing(),
    })
}

/// The window first, so a past end is clamped against the window it shows.
fn set_tape<H: AddressedPanePort<Pane: AxisPane> + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let input: TapeViewInput = parse(&value)?;
    let (end, window) = input.request()?;
    let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
    let tape = pane.native_tape().ok_or_else(|| invalid(NO_NATIVE_TAPE))?;
    if let Some(window) = window {
        tape.move_tape_window(window, input.file);
    }
    if let Some(end) = end {
        tape.move_tape_end(end);
    }
    let tape = tape.tape_frame().ok_or_else(|| invalid("no native tape"))?;
    answer(&TapeViewResult {
        tab_id: input.tab_id,
        pane_id: input.pane_id,
        tape,
    })
}

#[cfg(test)]
#[path = "price_axis_tests.rs"]
mod tests;
