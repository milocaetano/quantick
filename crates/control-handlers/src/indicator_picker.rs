//! The searchable indicator dialog's call: the picker contract over the
//! indicator owner.
use crate::call::answer;
use crate::indicator_host::IndicatorControlHost;
use crate::tabs::JournalAccess;
use crate::wire::indicator_picker::{
    EVENT_KIND, PICKER, PickerInput, PickerResult, request, result,
};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use quantick_control_host::journal::NewEvent;
use serde_json::Value;

/// Dock the picker call.
pub fn register<H: IndicatorControlHost + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register(spec_descriptor::<PickerInput, PickerResult>(&PICKER), set)
}

fn set<H: IndicatorControlHost + ?Sized, A: JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: PickerInput = serde_json::from_value(input.clone())
        .map_err(|e| ControlError::invalid_request(e.to_string()))?;
    let request = request(&input).map_err(ControlError::invalid_request)?;
    let (picker, entries) = host.indicators().indicator_picker(request);
    let result = result(&picker, entries, &input);
    access.record_event(NewEvent::by(
        "indicator",
        EVENT_KIND,
        actor,
        serde_json::json!({"indicator_picker": result}),
    ));
    answer(&result)
}

#[cfg(test)]
#[path = "indicator_picker_tests.rs"]
mod tests;
