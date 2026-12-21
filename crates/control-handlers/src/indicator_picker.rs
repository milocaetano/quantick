//! The searchable indicator dialog's call: the picker contract over the
//! indicator owner.
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::indicator_host::Indicators;
use crate::lend::Lend;
use crate::tabs::JournalAccess;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::indicator_picker::{
    EVENT_KIND, PICKER, PickerInput, PickerResult, request, result,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
use serde_json::{Value, json};

/// Dock the picker call.
///
/// # Errors
/// The capability is already docked.
pub fn register<H: Lend<Indicators> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<Set, H, A>(registry)
}

/// `indicator.picker.set`: one request on the dialog, and the sitting it leaves.
pub struct Set;
impl<H: Lend<Indicators> + ?Sized> Call<H> for Set {
    type Input = PickerInput;
    type Answer = PickerResult;
    const SPEC: CallSpec = CallSpec::journaled(PICKER, EVENT_KIND);
    fn run<A: JournalAccess>(
        input: PickerInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<PickerResult, ControlError> {
        let request =
            request(&input).map_err(|error| ControlError::invalid_request(error.to_string()))?;
        let (picker, entries) = host.lend().indicator_picker(request);
        Ok(result(&picker, entries, &input))
    }
    fn entry(_: Value, answer: &Value) -> Value {
        json!({ "indicator_picker": answer })
    }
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
