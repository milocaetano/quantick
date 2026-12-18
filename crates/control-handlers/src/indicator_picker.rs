//! The searchable indicator dialog's call: the picker contract over the
//! indicator owner.
use crate::call::{journal_answer, parse};
use crate::indicator_host::IndicatorControlHost;
use crate::tabs::JournalAccess;
use quantick_control::{envelope::ActorContext, error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use quantick_control_wire::indicator_picker::{
    EVENT_KIND, PICKER, PickerInput, PickerResult, request, result,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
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
    let request =
        request(&input).map_err(|error| ControlError::invalid_request(error.to_string()))?;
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

pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "indicator.picker.open",
    title: "Open and search the indicator library",
    reach: "the ƒx glyph on each pane header, searchable centered modal",
    keys: &[(
        Source::Authored,
        "the glyph is a pane header widget, not an entry in the toolbar's action enum",
    )],
    mapping: Mapping::Capabilities(&["indicator.picker.set"]),
}];

#[cfg(test)]
#[path = "indicator_picker_tests.rs"]
mod tests;
