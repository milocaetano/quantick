//! Save drawing uses the same addressed owner as the chart's native checkbox.
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::Lend;
use crate::{JournalAccess, chart_settings::ChartLook};
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::held::Invariant as _;
use quantick_control_wire::{
    chart::MODULE_ID,
    drawing_autosave::{self as wire, Input, Output},
};
use serde_json::json;

/// The addressed pane is valid, but its scope or persistence is not ready.
pub fn unavailable(reason: String) -> ControlError {
    let code = quantick_control::id::ErrorCode::new(
        quantick_control::error::codes::CAPABILITY_UNAVAILABLE,
    )
    .invariant("static error code");
    let mut error = ControlError::new(code, reason, true);
    error.context.details = Some(json!({ "reason": "drawing_autosave_not_written" }));
    error
}

/// Dock `chart.drawings.autosave.set`, outside every replay.
///
/// # Errors
/// A capability already docked.
pub fn register<H: Lend<ChartLook> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<Input, _, _>(registry)
}

impl<H: Lend<ChartLook> + ?Sized> Call<H> for Input {
    type Input = Self;
    type Answer = Output;
    // Journaled below, and only when the preference changed.
    const SPEC: CallSpec = CallSpec::untraced(wire::DRAWING_AUTOSAVE);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<Output, ControlError> {
        let (on, changed) = Lend::<ChartLook>::lend(host).drawing_autosave(
            input.tab_id.get(),
            input.pane_id.get(),
            input.on,
        )?;
        let result = Output {
            tab_id: input.tab_id,
            pane_id: input.pane_id,
            on,
            changed,
        };
        if changed {
            let payload = json!({ "drawing_autosave": result });
            (cx.access).record_event(NewEvent::by(MODULE_ID, wire::EVENT_KIND, cx.actor, payload));
        }
        Ok(result)
    }
}

#[cfg(test)]
#[path = "drawing_autosave_tests.rs"]
mod tests;
