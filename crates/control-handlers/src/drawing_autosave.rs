//! Save drawing uses the same addressed owner as the chart's native checkbox.
use crate::call::{register_typed_outside_replay, run_typed};
use crate::{JournalAccess, chart_settings::ChartStyleHost};
use quantick_control::{envelope::ActorContext, error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::held::Invariant as _;
use quantick_control_wire::{
    chart::MODULE_ID,
    drawing_autosave::{self as wire, Input, Output},
};
use serde_json::{Value, json};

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

pub fn register<H: ChartStyleHost + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    register_typed_outside_replay::<Input, Output, _, _>(registry, &wire::DRAWING_AUTOSAVE, set)
}

fn set<H: ChartStyleHost + ?Sized, A: JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    run_typed(host, input, |host, input: Input| {
        let (on, changed) = host.style_owner().drawing_autosave(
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
            access.record_event(NewEvent::by(
                MODULE_ID,
                wire::EVENT_KIND,
                actor,
                json!({ "drawing_autosave": result }),
            ));
        }
        Ok(result)
    })
}

#[cfg(test)]
#[path = "drawing_autosave_tests.rs"]
mod tests;
