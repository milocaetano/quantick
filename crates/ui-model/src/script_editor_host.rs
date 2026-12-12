//! The script editor's effects carried to settlement: an action dispatched
//! against the library, an idle save, a validation started and completed, a
//! validated edit published to the panes running it.
//!
//! Contract: the host implements [`EditorHost`] once over its registered
//! editor surface, script library and panes. Which intent follows which
//! effect, and what a stopped or unstartable validation reports, is decided
//! here. The host owns the validation thread and the clock: it spawns
//! [`validation`] off the frame and hands its receiver to [`completion`].
use crate::script_editor::{Effect, Intent};
use quantick_chart::indicator_registry::IndicatorRegistry;
use quantick_indicators::InputSpec;
use quantick_stores::script_library::{
    ScriptDocument, ScriptEditorAction, ScriptLibrary, ScriptLibraryPort,
};
use std::sync::mpsc::{Receiver, TryRecvError};

#[cfg(test)]
#[path = "script_editor_host_tests.rs"]
mod script_editor_host_tests;

/// One finished validation: revision, document, error and declared inputs.
pub type CompileResult = (u64, ScriptDocument, Option<String>, Vec<InputSpec>);

/// What the host lends the editor's effects.
pub trait EditorHost {
    /// Run `intent` through the host's registered editor surface.
    fn update(&mut self, intent: Intent) -> Vec<Effect>;
    /// The library actions and saves dispatch against.
    fn library(&mut self) -> &mut dyn ScriptLibraryPort;
    /// An editor save happened: suppress its file-watcher reload.
    fn observe_saved(&mut self, document: &ScriptDocument);
    /// Reload every pane running `document` with its validated source.
    fn publish(&mut self, document: &ScriptDocument);
    /// Start validating off the frame thread.
    ///
    /// # Errors
    ///
    /// Why no validation could start.
    fn validate(&mut self, revision: u64, document: ScriptDocument) -> Result<(), String>;
}

/// Dispatch one editor action and settle it synchronously.
///
/// # Errors
///
/// The library's or the editor's refusal of `action`.
///
/// # Panics
///
/// If the editor model breaks its contract: an action always settles into one
/// result.
pub fn apply(
    host: &mut impl EditorHost,
    action: ScriptEditorAction,
) -> Result<Option<ScriptDocument>, String> {
    for effect in host.update(Intent::Action(action)) {
        if let Effect::Dispatch { mut editor, action } = effect {
            let result = editor
                .dispatch(host.library(), action)
                .map_err(|error| error.to_string());
            for effect in host.update(Intent::ActionSettled { editor, result }) {
                match effect {
                    Effect::ObserveSaved(document) => host.observe_saved(&document),
                    Effect::ActionResult(result) => return result,
                    _ => unreachable!("action settlement effect"),
                }
            }
        }
    }
    unreachable!("synchronous editor action result")
}

/// Run `intent` and carry out its effects until none is left.
///
/// # Panics
///
/// If the editor model answers a validation intent with an action effect.
pub fn settle(host: &mut impl EditorHost, intent: Intent) {
    for effect in host.update(intent) {
        let next = match effect {
            Effect::Save { revision, document } => {
                let result = host
                    .library()
                    .save(&document)
                    .map_err(|error| error.to_string());
                Some(Intent::Saved {
                    revision,
                    document,
                    result,
                })
            }
            Effect::ObserveSaved(document) => {
                host.observe_saved(&document);
                None
            }
            Effect::Publish(document) => {
                host.publish(&document);
                None
            }
            Effect::Validate { revision, document } => host
                .validate(revision, document)
                .err()
                .map(|error| Intent::Failed { revision, error }),
            _ => unreachable!("validation effect route"),
        };
        if let Some(intent) = next {
            settle(host, intent);
        }
    }
}

/// The validation the host runs off the frame thread.
#[must_use]
pub fn validation(revision: u64, document: ScriptDocument) -> CompileResult {
    let (inputs, error) = match quantick_control_handlers::wire::script::validate_script(
        &document.source,
        &document.title,
    ) {
        Ok(inputs) => (inputs, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    (revision, document, error, inputs)
}

/// The pending validation's outcome, if it has one; clears `pending` then.
#[must_use]
pub fn completion(pending: &mut Option<(u64, Receiver<CompileResult>)>) -> Option<Intent> {
    let (revision, receiver) = pending.as_ref()?;
    let intent = match receiver.try_recv() {
        Ok((revision, document, error, inputs)) => Intent::Completed {
            revision,
            document,
            error,
            inputs,
        },
        Err(TryRecvError::Disconnected) => Intent::Failed {
            revision: *revision,
            error: "source validation worker stopped".into(),
        },
        Err(TryRecvError::Empty) => return None,
    };
    *pending = None;
    Some(intent)
}

/// Mark the saved file seen by every slot watching it, so a manual or idle
/// save never reloads through the watcher: only a current validation
/// completion may publish an editor edit.
pub fn observe_saved(
    library: &ScriptLibrary,
    registry: &mut IndicatorRegistry,
    document: &ScriptDocument,
) {
    if let Some(index) = library.index_of(&document.id)
        && let Some((_, modified)) = library.file_info(index)
    {
        let owners: Vec<_> = registry.watching(index).collect();
        for owner in owners {
            registry.observe_script(owner, modified);
        }
    }
}
