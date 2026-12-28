//! Source validation orchestration; stores remains the document/revision authority.
use crate::error::ModelError;
use crate::script_problems::{Found, Problems};
use quantick_control_handlers::script_editor::{add_by_hand, run_by_hand};
use quantick_control_wire::command::Invoke;
use quantick_control_wire::script_editor::{EditorOperation, by_hand};
use quantick_control_wire::window_menu::script_save_refused;
use quantick_engine::invariant::Invariant as _;
use quantick_indicators::InputSpec;
use quantick_indicators::script_runtime::script_stem;
use quantick_session::close_queue::CloseAnswer;
use quantick_stores::{
    script_editor::ScriptEditor,
    script_library::{ScriptDocument, ScriptEditorAction},
};
use std::ops::RangeInclusive;
use std::time::SystemTime;

#[path = "script_editor/leaving.rs"]
mod leaving;

/// The panel's width when first opened, in points.
const PANEL_WIDTH: f32 = 520.0;
/// The narrowest the panel resizes to, and what it leaves the chart, in points.
const PANEL_MIN_WIDTH: f32 = 320.0;

/// How often the open script's file is looked at for an outside save.
pub const LOOK_EVERY_MS: u64 = 1_000;

#[derive(Debug)]
pub struct State {
    editor: Option<Box<ScriptEditor>>,
    /// The action out for dispatch.
    settling: Option<Settling>,
    validation: Option<u64>,
    /// When the open script's file was last looked at, on the editor's clock,
    /// and its time of change then.
    looked: (u64, Option<SystemTime>),
    /// Whether the open script declares `strategy()`, once a check of it ended.
    strategy: Option<bool>,
    /// Run saved, and adds the script to the chart once its check is clean.
    run_waits: bool,
    /// The close question is up.
    leaving: bool,
    /// Why the last save of these edits was refused.
    refused: Option<String>,
    /// What just happened to the source, while it stays this revision.
    said: Option<(u64, Said)>,
    /// What the last check of the current text found, kept while a newer
    /// text waits for its own.
    problems: Problems,
    /// The panel covers the chart's width.
    pub maximized: bool,
    /// The app asks about the edits: the file is not followed meanwhile, so a
    /// save meets a version that lands under the question as one nobody read.
    pub covered: bool,
}
/// What an action out for dispatch owes once it settled.
#[derive(Debug)]
enum Settling {
    /// Another script opens when it succeeds.
    Open,
    /// The draft changes.
    Edit,
    Save {
        dirty: bool,
    },
    Discard {
        edits: bool,
    },
    /// With the source on file, when the charts running it lack it.
    Close(Option<ScriptDocument>),
    Read,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Said {
    Saved,
    Discarded,
    /// An edit came before the check Run waited for.
    RunStopped,
}
/// The charts running the open script.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Charts {
    pub on: usize,
    /// Those still drawing the version before the one on file.
    pub kept_old: usize,
    /// Those drawing nothing: the script stopped there with an error.
    pub stopped: usize,
}
/// `2 charts`.
fn charts_named(n: usize) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{n} chart{s}")
}
impl Default for State {
    fn default() -> Self {
        Self {
            editor: Some(Box::default()),
            settling: None,
            validation: None,
            looked: (0, None),
            strategy: None,
            run_waits: false,
            leaving: false,
            refused: None,
            said: None,
            problems: Problems::default(),
            maximized: false,
            covered: false,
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
    /// The check a pressed Run waited for ended: the panel sends
    /// [`Intent::Checked`].
    #[must_use]
    pub fn run_due(&self) -> bool {
        self.run_waits && !self.editor().validation_pending()
    }
    /// The calls that save the open script's unsaved edits; none when it
    /// holds none.
    #[must_use]
    pub fn save_to_quit(&self) -> Vec<Invoke> {
        let save = || by_hand(EditorOperation::Save);
        self.editor()
            .unsaved()
            .map(|_| save())
            .into_iter()
            .collect()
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
    /// The open script's name: its file name without `.js`, or a built-in's title.
    #[must_use]
    pub fn name(&self) -> &str {
        let Some(document) = self.editor().document.as_ref() else {
            return "";
        };
        if document.read_only {
            return &document.title;
        }
        script_stem(&document.id).unwrap_or(&document.id)
    }
    /// What hovering Save says.
    #[must_use]
    pub fn save_hover(&self, charts: Charts) -> String {
        if self.editor().unsaved().is_none() {
            "Nothing to save".to_owned()
        } else if charts.on == 0 {
            "Save (Ctrl+S)".to_owned()
        } else {
            format!("Save. Updates {}. (Ctrl+S)", charts_named(charts.on))
        }
    }
    /// The last check's error count as words; `None` when it found none.
    fn errors(&self) -> Option<String> {
        self.editor().diagnostics.as_ref()?;
        let rows = self.problems.rows().iter();
        let n = rows.filter(|row| row.error).count().max(1);
        Some(format!("{n} error{}", if n == 1 { "" } else { "s" }))
    }
    /// What saving a source with an error does to its charts; `None` on no
    /// chart. A strategy, before the save or after it, keeps no older version.
    /// Only the text tells one that does not load, so where it leaves a doubt
    /// both outcomes are said.
    fn saved_broken(&self, charts: Charts) -> Option<&'static str> {
        let editor = self.editor();
        let checked = self.strategy == Some(true);
        let [text, file] = [&*editor.text(), editor.on_file()].map(|it| it.contains("strategy"));
        let says = match (checked, text || (file && !checked)) {
            _ if charts.on == 0 => return None,
            _ if charts.stopped == charts.on => "It stays stopped on its charts.",
            (true, true) => "It stops on its charts.",
            (false, false) if charts.stopped == 0 => "Charts keep the last version that worked.",
            (false, false) => "Charts still running it keep the last version that worked.",
            _ => "A strategy stops on its charts. An indicator keeps the last version that worked.",
        };
        Some(says)
    }
    /// The panel's footer: what the check found, and what the charts draw.
    #[must_use]
    pub fn footer(&self, charts: Charts) -> String {
        let editor = self.editor();
        let document = editor.document.as_ref();
        let unsaved = editor.unsaved().is_some();
        let said = self.said.filter(|(at, _)| *at == editor.revision);
        let said = said.map(|(_, said)| said);
        let running = charts.on.saturating_sub(charts.kept_old + charts.stopped);
        let stopped = (charts.stopped > 0)
            .then(|| format!("Stopped with an error on {}.", charts_named(charts.stopped)));
        let mut parts = Vec::new();
        if said == Some(Said::Discarded) {
            parts.push("Edits discarded. Ctrl+Z brings them back.".to_owned());
        } else if let Some(errors) = self.errors().filter(|_| !unsaved) {
            parts.push(format!("Saved with {errors}."));
            parts.extend(
                match (charts.on, charts.on.saturating_sub(charts.stopped)) {
                    (_, 0) => None,
                    (on, drawn) if on == drawn => {
                        Some("Charts keep the last version that worked.".to_owned())
                    }
                    (_, drawn) => Some(format!(
                        "The last version that worked stays on {}.",
                        charts_named(drawn)
                    )),
                },
            );
            parts.extend(stopped);
        } else if editor.validation_pending() {
            parts.extend(self.problems.summary());
            parts.push("Checking source…".to_owned());
        } else if unsaved {
            let found = self.problems.summary();
            parts.push(found.unwrap_or_else(|| "No errors.".to_owned()));
        } else {
            parts.extend(self.problems.summary());
            let own = document.is_some_and(|document| !document.read_only);
            parts.extend(own.then(|| "Saved.".to_owned()));
            let drawn = if charts.on == 0 {
                "On no chart.".to_owned()
            } else if self.strategy == Some(true) {
                "Shown on the chart, not armed.".to_owned()
            } else if !own {
                format!("On {}.", charts_named(charts.on))
            } else if said == Some(Said::Saved) {
                format!("{} updated.", charts_named(running))
            } else {
                format!("Running on {}.", charts_named(running))
            };
            parts.extend((charts.on == 0 || running > 0).then_some(drawn));
            let old = charts.kept_old;
            parts.extend((old > 0).then(|| format!("{} kept the old version.", charts_named(old))));
            parts.extend(stopped);
        }
        if said == Some(Said::RunStopped) {
            let stopped = "Not added to the chart: edited before its check ended.";
            parts.push(stopped.to_owned());
        }
        parts.join(" ")
    }
    /// What the trader must know about the open source, and the label of the
    /// button that answers it with [`Intent::Discard`].
    #[must_use]
    pub fn notice(&self) -> Option<(String, Option<&'static str>)> {
        let editor = self.editor();
        if editor.document.as_ref()?.read_only {
            return Some(("Built-in script: read only.".to_owned(), None));
        }
        editor.unsaved()?;
        let load = "Load that version";
        let (elsewhere, discard) = if editor.saved_elsewhere() {
            let asked = "Saved by something else meanwhile. Save replaces that version.";
            (asked, load)
        } else {
            ("Edits not saved.", "Discard edits")
        };
        let refused = self.refused.as_deref().map(script_save_refused);
        Some((
            refused.unwrap_or_else(|| elsewhere.to_owned()),
            Some(discard),
        ))
    }
}
/// Whether the script panel takes the keyboard this frame: it was on screen
/// last frame, and it is `asking` its question, any control in it holds the
/// focus or, nothing being focused, the pointer rests on it with no dialog or
/// popup `covered` over it there. `panel_focused` is `None` when nothing is
/// focused.
#[must_use]
pub fn owns_keys(
    on_screen: bool,
    asking: bool,
    panel_focused: Option<bool>,
    pointer_over: bool,
    covered: bool,
) -> bool {
    on_screen && (asking || panel_focused.unwrap_or(pointer_over && !covered))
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
    /// Write the source to its file, an error in it or not.
    Save,
    /// Save, then put the script on the chart once its check is clean.
    Run,
    /// The check Run waited for ended.
    Checked,
    /// Make an editable copy of the open built-in named `new_id`.
    MakeCopy {
        new_id: String,
    },
    /// Drop the edits for the source on file.
    Discard,
    /// Close the panel, or ask first over unsaved edits.
    Close,
    /// The answer to that question.
    Leave(CloseAnswer),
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
impl Intent {
    /// Whether a button or key of the panel asked for it: the keyboard goes
    /// back to the source then.
    #[must_use]
    pub fn from_a_button(&self) -> bool {
        matches!(
            self,
            Self::Save
                | Self::Run
                | Self::MakeCopy { .. }
                | Self::Discard
                | Self::Leave(_)
                | Self::ToggleMaximized
        )
    }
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
        let effects = match intent {
            Intent::ActionSettled { editor, result } => settled(state, editor, result),
            Intent::Action(action) => dispatched(state, action),
            Intent::Save
            | Intent::Run
            | Intent::Checked
            | Intent::MakeCopy { .. }
            | Intent::Discard
            | Intent::Close
            | Intent::Leave(_) => {
                let calls = by_the_hand(state, intent);
                (!calls.is_empty())
                    .then_some(Effect::Hand(calls))
                    .into_iter()
                    .collect()
            }
            intent => followed(state, intent),
        };
        let editor = state.editor.as_deref();
        if editor.is_some_and(|editor| editor.unsaved().is_none()) {
            // Nothing is left to ask about, whoever saved or dropped the edits.
            (state.leaving, state.refused) = (false, None);
        }
        effects
    }
}

/// Send `action` to the editor's owner.
fn dispatched(state: &mut State, action: ScriptEditorAction) -> Vec<Effect> {
    let editor = state.editor.take().invariant("settled editor");
    let edits = editor.unsaved().is_some();
    state.settling = Some(match &action {
        ScriptEditorAction::Open { .. } | ScriptEditorAction::Copy { .. } => Settling::Open,
        ScriptEditorAction::ReplaceSource { .. } | ScriptEditorAction::Type { .. } => {
            Settling::Edit
        }
        ScriptEditorAction::Save => Settling::Save {
            dirty: editor.dirty,
        },
        ScriptEditorAction::Discard => Settling::Discard { edits },
        ScriptEditorAction::Close => {
            let owed = editor.source_edit_pending() && !edits;
            Settling::Close(editor.document.clone().filter(|_| owed))
        }
        ScriptEditorAction::Inspect => Settling::Read,
    });
    vec![Effect::Dispatch { editor, action }]
}

/// Take the editor back from an action, and what the action owes.
fn settled(
    state: &mut State,
    editor: Box<ScriptEditor>,
    result: Result<Option<ScriptDocument>, ModelError>,
) -> Vec<Effect> {
    assert!(state.editor.is_none(), "no action awaiting settlement");
    let editor = state.editor.insert(editor);
    let mut effects = Vec::new();
    match state.settling.take().invariant("action context") {
        Settling::Open if result.is_ok() => {
            // Another script's file may carry the same time.
            state.looked.1 = None;
            (state.strategy, state.run_waits, state.leaving) = (None, false, false);
            (state.refused, state.said) = (None, None);
            state.problems = Problems::default();
        }
        // The question was asked about another text.
        Settling::Edit => {
            state.leaving = false;
            // The next check is of the draft, not of the saved text.
            let stopped = std::mem::take(&mut state.run_waits)
                || matches!(state.said, Some((_, Said::RunStopped)));
            if stopped {
                state.said = Some((editor.revision, Said::RunStopped));
            }
        }
        Settling::Save { dirty } => match &result {
            Ok(document) => {
                // A Save that found the file already written must leave that
                // change for the watcher, which is what reloads the charts.
                if dirty
                    && editor.source_edit_pending()
                    && let Some(document) = document
                {
                    effects.push(Effect::ObserveSaved(document.clone()));
                    // One with an error too: its charts keep what they draw,
                    // and say it is stale.
                    effects.push(Effect::Publish(document.clone()));
                    editor.applied();
                }
                state.refused = None;
                if dirty && !state.run_waits {
                    state.said = Some((editor.revision, Said::Saved));
                }
            }
            Err(error) => {
                state.run_waits = false;
                state.refused = Some(error.to_string());
            }
        },
        Settling::Discard { edits: true } if result.is_ok() => {
            state.said = Some((editor.revision, Said::Discarded));
        }
        Settling::Close(owed) if result.is_ok() => {
            state.run_waits = false;
            effects.extend(owed.map(Effect::Publish));
        }
        _ => {}
    }
    effects.push(Effect::ActionResult(result));
    effects
}

/// The calls a button or key of the panel makes, in order.
fn by_the_hand(state: &mut State, intent: Intent) -> Vec<Invoke> {
    let editor = (state.editor.as_deref()).invariant("settle action before next intent");
    let Some(document) = editor.document.as_ref() else {
        return vec![];
    };
    match intent {
        Intent::Save => vec![by_hand(EditorOperation::Save)],
        Intent::Run => {
            state.run_waits = !document.read_only;
            // This one is not stopped yet.
            state.said = state.said.filter(|(_, said)| *said != Said::RunStopped);
            vec![run_by_hand(document)]
        }
        Intent::Checked => {
            state.run_waits = false;
            let clean = editor.diagnostics.is_none();
            clean.then(|| add_by_hand(document)).into_iter().collect()
        }
        Intent::MakeCopy { new_id } => {
            let id = document.id.clone();
            vec![by_hand(EditorOperation::Copy { id, new_id })]
        }
        Intent::Discard => vec![by_hand(EditorOperation::Discard)],
        Intent::Close if editor.unsaved().is_some() => {
            state.leaving = true;
            vec![]
        }
        Intent::Close => vec![by_hand(EditorOperation::Close)],
        Intent::Leave(answer) => leaving::answered(state, answer),
        _ => quantick_engine::invariant::broken("only a hand's intents make calls"),
    }
}

/// What the check and the file watch tell the panel.
fn followed(state: &mut State, intent: Intent) -> Vec<Effect> {
    let editor = (state.editor.as_mut()).invariant("settle action before next intent");
    match intent {
        Intent::Requests { actions } => vec![Effect::Requests { actions }],
        Intent::Look(_) if state.covered => vec![],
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
        Intent::ToggleMaximized => {
            state.maximized = !state.maximized;
            vec![]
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
        _ => quantick_engine::invariant::broken("matched before by its own function"),
    }
}

/// The problems of a check of `text` that ended in `error` alone.
fn only(text: &str, error: &str) -> Problems {
    Problems::new(text, Found::default(), Some(error))
}

#[cfg(test)]
#[path = "script_editor/tests.rs"]
mod tests;
