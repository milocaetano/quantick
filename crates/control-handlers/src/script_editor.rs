//! Source editor dispatch over the indicator owner, with no app dependency.
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::indicator_host::{Indicators, ScriptEditorPort};
use crate::lend::Lend;
use crate::script_tools::{SAVE_CAPABILITY_ID, SaveInput, ScriptRole};
use crate::tabs::JournalAccess;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::indicator_host::IndicatorRefusal;
use quantick_control_wire::script_editor::{
    EVENT_KIND, EditorInput, EditorOperation, EditorResult, MAX_PAGE, SCRIPT_EDITOR,
    ScriptDocument, by_hand,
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

/// The calls the script panel's Run makes for `document`, its draft now
/// `source`, each only once the one before it was accepted. A built-in is only
/// added to the focused chart. An indicator is saved over its file with
/// `script.save`, on file already or not: that call checks it over recent
/// bars, refuses one that throws, reloads the charts running it and adds it to
/// the focused one. `script.save` keeps a `strategy` in the strategy library,
/// not in this file, so one is saved by the editor itself, then added.
#[must_use]
pub fn run_by_hand(document: &ScriptDocument, source: &str, strategy: bool) -> Vec<Invoke> {
    let id = document.id.clone();
    let add = by_hand(EditorOperation::AddToChart { id });
    if document.read_only {
        return vec![add];
    }
    let mut calls = save_by_hand(document, source, strategy, true);
    if strategy {
        calls.push(add);
    }
    calls
}

/// The calls that save `document`'s draft, now `source`, over its file, as
/// Run does; an indicator also joins the focused chart when `attach`.
#[must_use]
pub fn save_by_hand(
    document: &ScriptDocument,
    source: &str,
    strategy: bool,
    attach: bool,
) -> Vec<Invoke> {
    let source = source.to_owned();
    if strategy {
        let edit = EditorOperation::ReplaceSource { source };
        return vec![by_hand(edit), by_hand(EditorOperation::Save)];
    }
    let save = SaveInput {
        name: document.id.clone(),
        source,
        role: ScriptRole::Indicator,
        replace: true,
        attach,
        tab_id: None,
    };
    vec![Invoke::new(CommandId::new(SAVE_CAPABILITY_ID), &save)]
}

/// The UI behaviours these calls perform, joined into the matrix by the manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "indicator.source.edit",
    title: "Read, copy, edit and run script source",
    reach: "the code icon on a script row of the indicator picker; the script panel right of the chart",
    keys: &[(
        Source::Authored,
        "Source code icon / Run (Ctrl+Enter) / Discard edits / Load the saved version / Make a copy / Close / source text editor",
    )],
    mapping: Mapping::Capabilities(&["indicator.library.edit", "script.save"]),
}];

#[cfg(test)]
#[path = "script_editor_tests.rs"]
mod tests;
