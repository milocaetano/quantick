//! `chart.time_axis.reset`: a time strip's, or open canvas's, double- and
//! triple-click by name, on the addressed pane
//! ([`crate::axis_pane::AxisPane`]).
use crate::call::{register_typed, run_addressed_pane};
use quantick_control::{envelope::ActorContext, error::ControlError, registry::RegistryError};
use quantick_control_wire::time_axis::{
    TimeAxis, TimeAxisResetInput, TimeAxisResetResult, TimeAxisTarget,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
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
    register_typed::<TimeAxisResetInput, TimeAxisResetResult, _, _>(
        registry,
        &quantick_control_wire::time_axis::TIME_AXIS_RESET,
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
    run_addressed_pane(
        host,
        value,
        |input: &TimeAxisResetInput| Ok((input.tab_id, input.pane_id, ())),
        |pane, input, ()| {
            let tape = input.axis == TimeAxis::Tape;
            let applied = match input.to {
                TimeAxisTarget::Opening => pane.reset_time_strip(tape),
                TimeAxisTarget::LiveOverview => !tape && pane.show_live_overview(),
                centre => !tape && pane.centre_live(centre == TimeAxisTarget::LiveCentreZoomIn),
            };
            input.to.outcome(applied).map_err(invalid)?;
            Ok(TimeAxisResetResult {
                tab_id: input.tab_id,
                pane_id: input.pane_id,
                viewport: pane.framing(),
                price_centre_pending: input.to.centres(),
            })
        },
    )
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "chart.time_axis.reset",
        title: "Reset a time axis to where it opened, or the candles to live with the last price centred",
        reach: "double-click the candles' time strip, or the tape's; double-click open canvas to centre the live price, triple-click it to zoom in too",
        keys: &[(
            Source::Authored,
            "a time-strip or canvas double- or triple-click the canvas handles directly",
        )],
        mapping: Mapping::Capabilities(&["chart.time_axis.reset"]),
    },
    UiBehaviour {
        id: "chart.zoom",
        title: "Zoom the chart's time window in or out",
        reach: "wheel on the canvas; drag on the time axis",
        keys: &[(
            Source::Authored,
            "a wheel and an axis drag the canvas handles directly; no registry names it",
        )],
        mapping: Mapping::Excluded {
            class: quantick_operability::ExclusionClass::PendingCapability,
            reason: "`chart.window.read` reports the time window; no capability changes its zoom. \
             Price-axis zoom has its own capability above. Tracked in issue 401",
        },
    },
];

#[cfg(test)]
#[path = "time_axis_tests.rs"]
mod tests;
