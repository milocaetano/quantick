//! The script editor's effects carried to settlement: an action dispatched
//! against the library, an idle save, a validation started and completed, a
//! validated edit published to the panes running it.
//!
//! Contract: the host implements [`EditorHost`] once over its registered
//! editor surface, script library and panes. Which intent follows which
//! effect, and what a stopped or unstartable validation reports, is decided
//! here. The host owns the validation thread and the clock: it spawns
//! [`validation`] off the frame and hands its receiver to [`completion`].
//! What the editor reads off the focused pane is [`FocusedPane`]'s.
use crate::error::ModelError;
use crate::indicator_layout::{PaneAt, PaneReads, saved_inputs_for, view_at};
use crate::input_orders::InputOrders;
use crate::script_editor::{Charts, Declared, Effect, Intent};
use crate::script_problems::Found;
use quantick_chart::indicator_registry::{IndicatorRegistry, TabSlot};
use quantick_chart::indicator_views::IndicatorView;
use quantick_control_wire::indicator_host::{IndicatorRefusal, NumericInputGate, ScriptView};
use quantick_control_wire::script_editor::{
    EditorResult, NumericValue, capture, capture_numeric_inputs, update_numeric_input,
};
use quantick_indicators::InputValue;
use quantick_indicators::javascript::{JsScript, LockScript, ScriptKind};
use quantick_indicators::script_runtime::{NOT_JAVASCRIPT, ScriptRuntime, is_javascript};
use quantick_stores::script_editor::ScriptEditor;
use quantick_stores::script_library::{
    STRATEGY, ScriptDocument, ScriptEditorAction, ScriptEntry, ScriptLibrary, ScriptLibraryPort,
};
use quantick_workspace::layout_store::LayoutStore;
use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

#[cfg(test)]
#[path = "script_editor_host_tests.rs"]
mod script_editor_host_tests;

/// One finished validation.
#[derive(Debug)]
pub struct CompileResult {
    pub revision: u64,
    pub document: ScriptDocument,
    /// Why the document does not load; `None` when it does.
    pub error: Option<String>,
    pub declared: Declared,
    /// The lint's findings, and the line `error` names.
    pub found: Found,
}

/// What the host lends the editor's effects.
pub trait EditorHost {
    /// Run `intent` through the host's registered editor surface.
    fn update(&mut self, intent: Intent) -> Vec<Effect>;
    /// The library actions and saves dispatch against.
    fn library(&mut self) -> &mut dyn ScriptLibraryPort;
    /// A save is about to replace the file of script `id`: note what order its
    /// saved input values are in.
    fn note_order(&mut self, id: &str);
    /// An editor save happened: suppress its file-watcher reload.
    fn observe_saved(&mut self, document: &ScriptDocument);
    /// Reload every pane running `document` with its validated source.
    fn publish(&mut self, document: &ScriptDocument);
    /// Start validating off the frame thread.
    ///
    /// # Errors
    ///
    /// Why no validation could start.
    fn validate(&mut self, revision: u64, document: ScriptDocument) -> Result<(), ModelError>;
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
) -> Result<Option<ScriptDocument>, ModelError> {
    for effect in host.update(Intent::Action(action)) {
        if let Effect::Dispatch { mut editor, action } = effect {
            if matches!(action, ScriptEditorAction::Save)
                && let Some(document) = editor.unsaved()
            {
                host.note_order(&document.id);
            }
            let result = editor
                .dispatch(host.library(), action)
                .map_err(|error| ModelError::host(error.to_string()));
            for effect in host.update(Intent::ActionSettled { editor, result }) {
                match effect {
                    Effect::ObserveSaved(document) => host.observe_saved(&document),
                    Effect::Publish(document) => host.publish(&document),
                    Effect::ActionResult(result) => return result,
                    _ => quantick_engine::invariant::broken("action settlement effect"),
                }
            }
        }
    }
    quantick_engine::invariant::broken("synchronous editor action result")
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
                host.note_order(&document.id);
                let result = host
                    .library()
                    .save(&document)
                    .map_err(|error| ModelError::host(error.to_string()));
                Some(Intent::Saved {
                    revision,
                    document,
                    result,
                })
            }
            Effect::Look { id, seen } => {
                let library = host.library();
                let modified = library.modified(&id).filter(|at| Some(*at) != seen);
                modified.and_then(|modified| {
                    let source = library.read(&id).ok()?.source;
                    Some(Intent::OnFile { modified, source })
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
            Effect::Validate { revision, document } => {
                host.validate(revision, document)
                    .err()
                    .map(|error| Intent::Failed {
                        revision,
                        error: error.to_string(),
                    })
            }
            _ => quantick_engine::invariant::broken("validation effect route"),
        };
        if let Some(intent) = next {
            settle(host, intent);
        }
    }
}

/// Settle the editor's idle tick for the frame at `frame`, timed from the
/// editor's `epoch`, and follow a file something else saved.
pub fn tick(host: &mut impl EditorHost, epoch: Instant, frame: Instant) {
    let elapsed = frame.saturating_duration_since(epoch).as_millis();
    let now = u64::try_from(elapsed).unwrap_or(u64::MAX);
    settle(host, Intent::Tick(now));
    settle(host, Intent::Look(Some(now)));
}

/// The validation the host runs off the frame thread: a `.js` document
/// loads on `runtime`, the engine the shell lends, as its pane would, and
/// its text, as the panel shows it, is linted.
#[must_use]
pub fn validation(
    revision: u64,
    document: ScriptDocument,
    runtime: &'static dyn ScriptRuntime,
) -> CompileResult {
    let validated = if document.id.starts_with(STRATEGY) {
        (LockScript::load(runtime, &document.source).map(|_| Declared::default()))
            .map_err(|error| (error.to_string(), error.line))
    } else if is_javascript(&document.id) {
        JsScript::load(runtime, &document.source)
            .map(|loaded| {
                let declared = loaded.declaration();
                Declared {
                    inputs: declared.inputs.clone(),
                    strategy: declared.kind == ScriptKind::Strategy,
                }
            })
            .map_err(|error| (error.to_string(), error.line))
    } else {
        Err((NOT_JAVASCRIPT.to_owned(), None))
    };
    let mut found = Found::default();
    // The lint reads no more than it may; a longer script is the engine's alone.
    if is_javascript(&document.id) && document.source.len() <= quantick_script_lint::MAX_BYTES {
        found.lint = quantick_script_lint::check(&document.source.replace("\r\n", "\n"));
    }
    let (declared, error) = match validated {
        Ok(declared) => (declared, None),
        Err((error, line)) => {
            found.error_line = line.and_then(|line| u32::try_from(line).ok());
            (Declared::default(), Some(error))
        }
    };
    CompileResult {
        revision,
        document,
        error,
        declared,
        found,
    }
}

/// The pending validation's outcome, if it has one; clears `pending` then.
#[must_use]
pub fn completion(pending: &mut Option<(u64, Receiver<CompileResult>)>) -> Option<Intent> {
    let (revision, receiver) = pending.as_ref()?;
    let intent = match receiver.try_recv() {
        Ok(CompileResult {
            revision,
            document,
            error,
            declared,
            found,
        }) => Intent::Completed {
            revision,
            document,
            error,
            declared,
            found,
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

/// The focused pane as the editor reads it: which slot runs which script,
/// and the durable inputs a numeric edit starts from, never a live preview.
pub struct FocusedPane<'a, P> {
    pub panes: P,
    pub registry: &'a IndicatorRegistry,
    pub store: &'a LayoutStore,
    /// What order each script's saved values are in.
    pub orders: &'a InputOrders,
    pub at: PaneAt,
}

impl<P: PaneReads> FocusedPane<'_, P> {
    /// The slot script `id` holds on this pane.
    pub fn attached(&self, id: &str) -> Option<TabSlot> {
        let pane = self.panes.pane(self.at)?.id;
        let (workspace, tab) = (self.panes.workspace(), self.at.0);
        let mut owners = self.registry.script_slots(id);
        owners.find(|owner| owner.workspace == workspace && owner.tab == tab && owner.pane == pane)
    }

    /// The charts of this workspace running script `id`; those that still draw
    /// an older version than its file holds say so by their own stale marks,
    /// those that stopped by their error.
    pub fn charts(&self, id: &str) -> Charts {
        let here = self.panes.workspace();
        let view = |owner: &TabSlot| view_at(&self.panes, *owner);
        let stopped = |owner: &TabSlot| view(owner).is_some_and(|view| view.error.is_some());
        let stale = |owner: &TabSlot| {
            !stopped(owner) && view(owner).is_some_and(|view| view.stale.is_some())
        };
        let on = self.registry.script_slots(id);
        let on: Vec<_> = on.filter(|owner| owner.workspace == here).collect();
        let count = |owners: &mut dyn Iterator<Item = &TabSlot>| {
            let charts: BTreeSet<_> = owners.map(|owner| (owner.tab, owner.pane)).collect();
            charts.len()
        };
        Charts {
            on: count(&mut on.iter()),
            kept_old: count(&mut on.iter().filter(|owner| stale(owner))),
            stopped: count(&mut on.iter().filter(|owner| stopped(owner))),
        }
    }

    fn view(&self, target: TabSlot) -> Option<&IndicatorView> {
        let views = self.panes.pane(self.at)?.views.all();
        views.iter().find(|view| view.slot == target.slot)
    }

    /// The saved values of the slot `owner`, one per input its `view` declares.
    fn saved(&self, owner: TabSlot, view: &IndicatorView) -> Option<Vec<InputValue>> {
        let (panes, registry) = (&self.panes, self.registry);
        saved_inputs_for(panes, registry, self.store, self.orders, (owner, view))
    }

    /// The slot and values that set script `id`'s input `name` to `value`.
    ///
    /// # Errors
    ///
    /// [`NumericInputGate::admit`]'s refusal, `InputsUnavailable` without
    /// saved inputs, or the edit's own rejection.
    pub fn numeric_input(
        &self,
        editor: &ScriptEditor,
        settings_open: bool,
        id: &str,
        name: &str,
        value: &NumericValue,
    ) -> Result<(TabSlot, Vec<InputValue>), IndicatorRefusal> {
        let view =
            self.attached(id)
                .map_or(ScriptView::NotAttached, |target| match self.view(target) {
                    None => ScriptView::NotLoaded,
                    Some(view) => ScriptView::Loaded {
                        stale: view.stale.is_some(),
                        inputs_ready: editor.inputs_ready(&view.descriptor.inputs),
                        view: (target, view),
                    },
                });
        let (target, view) = NumericInputGate {
            script_open: (editor.document.as_ref()).is_some_and(|document| document.id == id),
            settings_open,
            diagnostics: editor.diagnostics.is_some(),
            view,
        }
        .admit()?;
        let saved = (self.saved(target, view)).ok_or(IndicatorRefusal::InputsUnavailable)?;
        let values = update_numeric_input(&view.descriptor.inputs, &saved, name, value)?;
        Ok((target, values))
    }

    /// The editor and one library page, with the open script's numeric
    /// inputs once its view here has settled.
    pub fn inspect(
        &self,
        editor: &ScriptEditor,
        entries: &[ScriptEntry],
        offset: usize,
        limit: usize,
    ) -> EditorResult {
        let mut result = capture(editor, entries, offset, limit);
        if let Some(document) = &result.document
            && let Some(owner) = self.attached(&document.id)
            && let Some(view) = self.view(owner)
            && editor.inputs_ready(&view.descriptor.inputs)
            && let Some(saved) = self.saved(owner, view)
        {
            result.numeric_inputs = capture_numeric_inputs(&view.descriptor.inputs, &saved);
        }
        result
    }
}
