//! Source validation orchestration; stores remains the document/revision authority.
use crate::error::ModelError;
use crate::script_problems::{Found, Problems};
use quantick_control_handlers::script_editor::{run_by_hand, save_by_hand};
use quantick_control_wire::command::Invoke;
use quantick_control_wire::held::Invariant as _;
use quantick_control_wire::script_editor::{EditorOperation, by_hand};
use quantick_indicators::InputSpec;
use quantick_stores::{
    script_editor::ScriptEditor,
    script_library::{ScriptDocument, ScriptEditorAction},
};
use std::ops::RangeInclusive;
use std::time::SystemTime;

/// The panel's width when first opened, in points.
const PANEL_WIDTH: f32 = 520.0;
/// The narrowest the panel resizes to, and what it leaves the chart, in points.
const PANEL_MIN_WIDTH: f32 = 320.0;

/// How often the open script's file is looked at for an outside save.
pub const LOOK_EVERY_MS: u64 = 1_000;

#[derive(Debug)]
pub struct State {
    editor: Option<Box<ScriptEditor>>,
    dirty_save: Option<bool>,
    /// The action out opens another script when it succeeds.
    opens: bool,
    validation: Option<u64>,
    /// When the open script's file was last looked at, on the editor's clock,
    /// and its time of change then.
    looked: (u64, Option<SystemTime>),
    /// Whether the open script declares `strategy()`, once a check of it ended.
    strategy: Option<bool>,
    /// Run was pressed before that was known.
    run_waits: bool,
    /// What the last check of the current text found, kept while a newer
    /// text waits for its own.
    problems: Problems,
    /// The panel covers the chart's width.
    pub maximized: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            editor: Some(Box::default()),
            dirty_save: None,
            opens: false,
            validation: None,
            looked: (0, None),
            strategy: None,
            run_waits: false,
            problems: Problems::default(),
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
    /// What the last check of the open script found.
    #[must_use]
    pub fn problems(&self) -> &Problems {
        &self.problems
    }
    /// Run was pressed while the script's first check was out, and it ended:
    /// the panel sends [`Intent::Run`] again.
    #[must_use]
    pub fn run_due(&self) -> bool {
        self.run_waits && self.strategy.is_some()
    }
    /// The calls that save the open script's unsaved edits as Run does, on no
    /// chart that does not run it; none when it holds none.
    #[must_use]
    pub fn save_to_quit(&self) -> Vec<Invoke> {
        let strategy = self.strategy == Some(true);
        (self.editor().unsaved()).map_or_else(Vec::new, |document| {
            save_by_hand(document, &document.source, strategy, false)
        })
    }
    /// The panel's first width and the widths it resizes between, `available`
    /// points being free. Maximized, it takes them all.
    #[must_use]
    pub fn width(&self, available: f32) -> (f32, RangeInclusive<f32>) {
        if self.maximized {
            return (available, available..=available);
        }
        let widest = (available - PANEL_MIN_WIDTH).max(PANEL_MIN_WIDTH);
        (PANEL_WIDTH.min(widest), PANEL_MIN_WIDTH..=widest)
    }
    /// The panel's footer, `kept_old` charts still drawing the version before
    /// the one on file.
    #[must_use]
    pub fn footer(&self, kept_old: usize) -> String {
        let status = self.status();
        let status = match self.problems.summary() {
            Some(summary) => format!("{summary} {status}"),
            None => status.to_owned(),
        };
        match kept_old {
            0 => status,
            1 => format!("{status} 1 chart kept the old version."),
            n => format!("{status} {n} charts kept the old version."),
        }
    }
    /// What the trader must know about the open source, and the label of the
    /// button that answers it with [`Intent::Discard`].
    #[must_use]
    pub fn notice(&self) -> Option<(&'static str, Option<&'static str>)> {
        let editor = self.editor();
        if editor.document.as_ref()?.read_only {
            Some(("Built-in script: read only.", None))
        } else if editor.saved_elsewhere() {
            let asked = "This script was saved elsewhere. Run replaces it with your text.";
            Some((asked, Some("Load the saved version")))
        } else {
            (editor.dirty).then_some(("Edits not saved.", Some("Discard edits")))
        }
    }
    fn status(&self) -> &'static str {
        let editor = self.editor();
        if editor.diagnostics.is_some() {
            "The chart keeps the last valid version."
        } else if editor.validation_pending() {
            "Checking source…"
        } else if editor.dirty {
            "Run saves and applies this source."
        } else if editor.document.as_ref().is_some_and(|file| file.read_only) {
            "Make a copy to edit this source."
        } else {
            "Saved."
        }
    }
}
/// Whether the script panel takes the keyboard this frame: it was on screen
/// last frame, and any control in it holds the focus or, nothing being focused,
/// the pointer rests on it with no dialog or popup `covered` over it there.
/// `panel_focused` is `None` when nothing is focused.
#[must_use]
pub fn owns_keys(
    on_screen: bool,
    panel_focused: Option<bool>,
    pointer_over: bool,
    covered: bool,
) -> bool {
    on_screen && panel_focused.unwrap_or(pointer_over && !covered)
}
/// What a checked script declares.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Declared {
    pub inputs: Vec<InputSpec>,
    /// `strategy()`, not `indicator()`.
    pub strategy: bool,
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
    /// Drop the edits for the source on file.
    Discard,
    Close,
    ToggleMaximized,
    /// Look whether something else changed the open script's file: at once,
    /// or at this time when the last look is [`LOOK_EVERY_MS`] old.
    Look(Option<u64>),
    /// The open script's file, changed at `modified`, holds `source`.
    OnFile {
        modified: SystemTime,
        source: String,
    },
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
        declared: Declared,
        /// The lint's findings, and the line `error` names.
        found: Found,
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
    /// Read script `id` if its file changed after `seen`.
    Look {
        id: String,
        seen: Option<SystemTime>,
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
                if std::mem::take(&mut state.opens) && result.is_ok() {
                    // Another script's file may carry the same time.
                    state.looked.1 = None;
                    (state.strategy, state.run_waits) = (None, false);
                    state.problems = Problems::default();
                }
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
                    Intent::Run { source } => {
                        let source = editor.file_text(&source);
                        let Some(document) = editor.document.as_ref() else {
                            return vec![];
                        };
                        let strategy = match state.strategy {
                            // A built-in runs one way.
                            None if document.read_only => false,
                            None => {
                                state.run_waits = true;
                                return vec![];
                            }
                            Some(strategy) => strategy,
                        };
                        state.run_waits = false;
                        let calls = run_by_hand(document, &source, strategy);
                        editor.runs(source);
                        vec![Effect::Hand(calls)]
                    }
                    Intent::Discard => {
                        let source = editor.on_file().to_owned();
                        let operation = EditorOperation::ReplaceSource { source };
                        vec![Effect::Hand(vec![by_hand(operation)])]
                    }
                    Intent::Look(now) => {
                        let (last, seen) = state.looked;
                        if now.is_some_and(|now| now < last + LOOK_EVERY_MS) {
                            return vec![];
                        }
                        state.looked.0 = now.unwrap_or(last);
                        let id = (editor.document.as_ref()).map(|document| document.id.clone());
                        let seen = seen.filter(|_| now.is_some());
                        id.map(|id| Effect::Look { id, seen }).into_iter().collect()
                    }
                    Intent::OnFile { modified, source } => {
                        state.looked.1 = Some(modified);
                        editor.follow(source);
                        vec![]
                    }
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
                        state.opens = matches!(
                            action,
                            ScriptEditorAction::Open { .. } | ScriptEditorAction::Copy { .. }
                        );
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
                        vec![if editor.saves_when_idle() {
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
                        Ok(()) => {
                            editor.wrote(document.source.clone());
                            vec![
                                Effect::ObserveSaved(document.clone()),
                                Effect::Validate { revision, document },
                            ]
                        }
                        Err(error) => {
                            state.validation = None;
                            let error = error.to_string();
                            if revision == editor.revision {
                                state.problems = only(&editor.text(), &error);
                            }
                            editor.complete(revision, Some(error), vec![]);
                            editor.dirty = true;
                            vec![]
                        }
                    },
                    Intent::Completed {
                        revision,
                        document,
                        error,
                        declared,
                        found,
                    } => {
                        state.validation = None;
                        let latest = revision == editor.revision;
                        if latest && (error.is_none() || state.strategy.is_none()) {
                            state.strategy = Some(declared.strategy);
                        }
                        if latest {
                            let text = document.source.replace("\r\n", "\n");
                            state.problems = Problems::new(&text, found, error.as_deref());
                        }
                        let publish = error.is_none() && editor.publishes();
                        if editor.complete(revision, error, declared.inputs) && publish {
                            vec![Effect::Publish(document)]
                        } else {
                            vec![]
                        }
                    }
                    Intent::Failed { revision, error } => {
                        state.validation = None;
                        if revision == editor.revision {
                            state.strategy.get_or_insert(false);
                            state.problems = only(&editor.text(), &error);
                        }
                        editor.complete(revision, Some(error.to_string()), vec![]);
                        vec![]
                    }
                    Intent::ActionSettled { .. } => quantick_control_wire::held::broken(
                        "ActionSettled is matched in the outer arm before this inner match",
                    ),
                }
            }
        }
    }
}

/// The problems of a check of `text` that ended in `error` alone.
fn only(text: &str, error: &str) -> Problems {
    Problems::new(text, Found::default(), Some(error))
}

#[cfg(test)]
#[path = "script_editor/tests.rs"]
mod tests;
