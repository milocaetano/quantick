//! The searchable indicator dialog's call: the picker contract over the
//! indicator owner.
use crate::call::{journal_answer, parse};
use crate::indicator_host::IndicatorControlHost;
use crate::tabs::JournalAccess;
use crate::wire::indicator_picker::{
    EVENT_KIND, PICKER, PickerInput, PickerResult, request, result,
};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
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
    let input: PickerInput = parse(input)?;
    let request = request(&input).map_err(ControlError::invalid_request)?;
    let (picker, entries) = host.indicators().indicator_picker(request);
    let result = result(&picker, entries, &input);
    journal_answer(
        access,
        actor,
        "indicator",
        EVENT_KIND,
        Some("indicator_picker"),
        &result,
    )
}

#[cfg(test)]
#[path = "indicator_picker_tests.rs"]
mod tests;
