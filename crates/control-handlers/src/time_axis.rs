//! `chart.time_axis.reset`: a time strip's, or open canvas's, double- and
//! triple-click by name, on the addressed pane
//! ([`crate::axis_pane::AxisPane`]).
use crate::call::{answer, parse};
use crate::wire::time_axis::{TimeAxis, TimeAxisResetInput, TimeAxisResetResult, TimeAxisTarget};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;

use crate::addressed_pane::AddressedPanePort;
use crate::axis_pane::AxisPane;
use crate::invalid;
use quantick_control_host::actions::ActionRegistry;

/// Dock `chart.time_axis.reset`.
///
/// # Errors
/// A capability already docked.
pub fn register<H: AddressedPanePort<Pane: AxisPane> + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register(
        spec_descriptor::<
            crate::wire::time_axis::TimeAxisResetInput,
            crate::wire::time_axis::TimeAxisResetResult,
        >(&crate::wire::time_axis::TIME_AXIS_RESET),
        reset_time,
    )
}

/// The gestures' own paths and eligibility, so the call and the clicks
/// cannot drift.
fn reset_time<H: AddressedPanePort<Pane: AxisPane> + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let input: TimeAxisResetInput = parse(&value)?;
    let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
    let tape = input.axis == TimeAxis::Tape;
    let applied = match input.to {
        TimeAxisTarget::Opening => pane.reset_time_strip(tape),
        TimeAxisTarget::LiveOverview => !tape && pane.show_live_overview(),
        centre => !tape && pane.centre_live(centre == TimeAxisTarget::LiveCentreZoomIn),
    };
    input.to.outcome(applied).map_err(invalid)?;
    answer(&TimeAxisResetResult {
        tab_id: input.tab_id,
        pane_id: input.pane_id,
        viewport: pane.framing(),
        price_centre_pending: input.to.centres(),
    })
}

#[cfg(test)]
#[path = "time_axis_tests.rs"]
mod tests;
