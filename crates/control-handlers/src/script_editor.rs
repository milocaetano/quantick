//! Source editor dispatch over the indicator owner, with no app dependency.
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::indicator_host::{Indicators, ScriptEditorPort};
use crate::lend::Lend;
use crate::tabs::JournalAccess;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::indicator_host::IndicatorRefusal;
use quantick_control_wire::script_editor::{
    EVENT_KIND, EditorInput, EditorOperation, EditorResult, MAX_PAGE, SCRIPT_EDITOR,
};
use quantick_operability::{Mapping, Source, UiBehaviour};

/// Dock the editor call; a replay never records or runs it.
///
/// # Errors
/// The capability is already docked.
pub fn register<H: Lend<Indicators> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<Edit, H, A>(registry)
}

/// `indicator.library.edit`: one editor request, journaled as the state it
/// leaves.
pub struct Edit;
impl<H: Lend<Indicators> + ?Sized> Call<H> for Edit {
    type Input = EditorInput;
    type Answer = EditorResult;
    const SPEC: CallSpec = CallSpec::untraced(SCRIPT_EDITOR);
    fn run<A: JournalAccess>(
        input: EditorInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<EditorResult, ControlError> {
        let result = run(&mut *host.lend(), input)?;
        cx.access.record_event(NewEvent::by(
            "indicator",
            EVENT_KIND,
            cx.actor,
            serde_json::json!({"script_editor": {
                "open": result.document.is_some(), "revision": result.revision,
                "dirty": result.dirty, "compiling": result.compiling,
            }}),
        ));
        Ok(result)
    }
}

/// Run one editor request and read the editor back.
///
/// # Errors
///
/// The page is out of range, or the owner refuses the operation.
pub fn run(
    host: &mut (impl ScriptEditorPort + ?Sized),
    input: EditorInput,
) -> Result<EditorResult, IndicatorRefusal> {
    if input.limit == 0 || input.limit > MAX_PAGE {
        return Err(IndicatorRefusal::Rejected(
            "limit must be in 1..=64".to_owned(),
        ));
    }
    match input.operation {
        EditorOperation::SetNumericInput { id, name, value } => {
            host.set_script_numeric_input(&id, &name, value)?;
        }
        EditorOperation::AddToChart { id } => host.add_library_script(&id)?,
        operation => {
            if let Some(action) = operation.action() {
                host.script_editor(action)?;
            }
        }
    }
    Ok(host.script_library_state(input.offset, input.limit))
}

/// The UI behaviours these calls perform, joined into the matrix by the manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "indicator.source.edit",
    title: "Read, copy and edit script source",
    reach: "the code icon on a script row of the indicator picker (Ctrl+Enter); script source window",
    keys: &[(
        Source::Authored,
        "Source code icon / Create editable copy / Save / source text editor",
    )],
    mapping: Mapping::Capabilities(&["indicator.library.edit"]),
}];

#[cfg(test)]
#[path = "script_editor_tests.rs"]
mod tests;
