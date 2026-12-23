//! Source validation orchestration; stores remains the document/revision authority.
use crate::error::ModelError;
use quantick_control_wire::held::Invariant as _;
use quantick_control_handlers::script_editor::run_by_hand;
use quantick_control_wire::command::Invoke;
use quantick_control_wire::script_editor::{EditorOperation, by_hand};
use quantick_indicators::InputSpec;
use quantick_stores::{
    script_editor::ScriptEditor,
    script_library::{ScriptDocument, ScriptEditorAction},
};

#[derive(Debug)]
pub struct State {
    editor: Option<Box<ScriptEditor>>,
    dirty_save: Option<bool>,
    validation: Option<u64>,
    /// The panel covers the chart's width.
    pub maximized: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            editor: Some(Box::default()),
            dirty_save: None,
            validation: None,
            maximized: false,
        }
    }
}
impl State {
    /// The host settles synchronous dispatch before any observation or next intent.
    pub fn editor(&self) -> &ScriptEditor {
        self.editor
            .as_deref()
            .invariant("script action must settle before observation")
    }
    /// The panel's footer word on a source with no error.
    pub fn status(&self) -> &'static str {
        let editor = self.editor();
        if editor.validation_pending() && !editor.dirty {
            "Checking source…"
        } else if editor.dirty {
            "Waiting for typing to stop…"
        } else if editor.document.as_ref().is_some_and(|file| file.read_only) {
            "Make a copy to edit this source."
        } else {
            "Saved"
        }
    }
}
/// Whether the script panel takes the keyboard this frame: it was on screen
/// last frame, and its source holds the focus or, nothing being focused, the
/// pointer rests on it with no dialog or popup `covered` over it there.
/// `source_focused` is `None` when nothing is focused.
#[must_use]
pub fn owns_keys(
    on_screen: bool,
    source_focused: Option<bool>,
    pointer_over: bool,
    covered: bool,
) -> bool {
    on_screen && source_focused.unwrap_or(pointer_over && !covered)
}
#[derive(Debug)]
pub enum Intent {
    /// Typing, sent straight to the editor.
    Requests {
        actions: Vec<ScriptEditorAction>,
    },
    /// Run, with the draft as the panel holds it.
    Run {
        source: String,
    },
    /// Make an editable copy of the open built-in named `new_id`.
    MakeCopy {
        new_id: String,
    },
    Close,
    ToggleMaximized,
    Action(ScriptEditorAction),
    ActionSettled {
        editor: Box<ScriptEditor>,
        result: Result<Option<ScriptDocument>, ModelError>,
    },
    Tick(u64),
    Saved {
        revision: u64,
        document: ScriptDocument,
        result: Result<(), ModelError>,
    },
    Completed {
        revision: u64,
        document: ScriptDocument,
        error: Option<String>,
        inputs: Vec<InputSpec>,
    },
    Failed {
        revision: u64,
        error: String,
    },
}
#[derive(Debug, PartialEq)]
pub enum Effect {
    Requests {
        actions: Vec<ScriptEditorAction>,
    },
    /// Calls made as the trader's hand, in order.
    Hand(Vec<Invoke>),
    Dispatch {
        editor: Box<ScriptEditor>,
        action: ScriptEditorAction,
    },
    ActionResult(Result<Option<ScriptDocument>, ModelError>),
    Save {
        revision: u64,
        document: ScriptDocument,
    },
    Validate {
        revision: u64,
        document: ScriptDocument,
    },
    ObserveSaved(ScriptDocument),
    Publish(ScriptDocument),
}
pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Vec<Effect>;
    fn update(state: &mut State, intent: Intent) -> Vec<Effect> {
        match intent {
            Intent::ActionSettled { editor, result } => {
                assert!(state.editor.is_none(), "no action awaiting settlement");
                state.editor = Some(editor);
                let saved = state.dirty_save.take().invariant("action context");
                let mut effects = Vec::new();
                // A Save that found the file already written must leave that
                // change for the watcher, which is what reloads the charts.
                let wrote = saved && state.editor().source_edit_pending();
                if wrote && let Ok(Some(document)) = &result {
                    effects.push(Effect::ObserveSaved(document.clone()));
                }
                effects.push(Effect::ActionResult(result));
                effects
            }
            intent => {
                let editor = state
                    .editor
                    .as_mut()
                    .invariant("settle action before next intent");
                match intent {
                    Intent::Requests { actions } => vec![Effect::Requests { actions }],
                    Intent::Run { source } => (editor.document.as_ref())
                        .map(|document| {
                            let on_file = !editor.dirty && source == document.source;
                            Effect::Hand(run_by_hand(document, &source, on_file))
                        })
                        .into_iter()
                        .collect(),
                    Intent::MakeCopy { new_id } => (editor.document.as_ref())
                        .map(|document| {
                            let id = document.id.clone();
                            Effect::Hand(vec![by_hand(EditorOperation::Copy { id, new_id })])
                        })
                        .into_iter()
                        .collect(),
                    Intent::Close => vec![Effect::Hand(vec![by_hand(EditorOperation::Close)])],
                    Intent::ToggleMaximized => {
                        state.maximized = !state.maximized;
                        vec![]
                    }
                    Intent::Action(action) => {
                        state.dirty_save =
                            Some(matches!(action, ScriptEditorAction::Save) && editor.dirty);
                        vec![Effect::Dispatch {
                            editor: state.editor.take().invariant("settled editor"),
                            action,
                        }]
                    }
                    Intent::Tick(now) => {
                        if state.validation.is_some() {
                            return vec![];
                        }
                        let Some((revision, document)) = editor.due(now) else {
                            return vec![];
                        };
                        state.validation = Some(revision);
                        vec![if editor.dirty {
                            Effect::Save { revision, document }
                        } else {
                            Effect::Validate { revision, document }
                        }]
                    }
                    Intent::Saved {
                        revision,
                        document,
                        result,
                    } => match result {
                        Ok(()) => vec![
                            Effect::ObserveSaved(document.clone()),
                            Effect::Validate { revision, document },
                        ],
                        Err(error) => {
                            state.validation = None;
                            editor.complete(revision, Some(error.to_string()), vec![]);
                            editor.dirty = true;
                            vec![]
                        }
                    },
                    Intent::Completed {
                        revision,
                        document,
                        error,
                        inputs,
                    } => {
                        state.validation = None;
                        let publish = error.is_none() && editor.source_edit_pending();
                        if editor.complete(revision, error, inputs) && publish {
                            vec![Effect::Publish(document)]
                        } else {
                            vec![]
                        }
                    }
                    Intent::Failed { revision, error } => {
                        state.validation = None;
                        editor.complete(revision, Some(error.to_string()), vec![]);
                        vec![]
                    }
                    Intent::ActionSettled { .. } => quantick_control_wire::held::broken("ActionSettled is matched in the outer arm before this inner match"),
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "script_editor/tests.rs"]
mod tests;
