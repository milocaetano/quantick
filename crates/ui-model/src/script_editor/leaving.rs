//! The question the panel asks before it closes over unsaved edits: its
//! words, the button that starts with the keyboard, and the calls each answer
//! makes. Contract: the panel paints [`State::question`] and sends the
//! button's answer as [`super::Intent::Leave`]; nothing closes unless the
//! edits are on file or the trader let them go.
use super::{Charts, State, charts_named};
use quantick_control_wire::command::Invoke;
use quantick_control_wire::script_editor::{EditorOperation, by_hand};
use quantick_control_wire::window_menu::{
    CLOSE_CANCEL, CLOSE_WITHOUT_SAVING, EXIT_SAVE_SCRIPT, script_save_refused, script_unsaved,
};
use quantick_session::close_queue::CloseAnswer;
use quantick_session::prompt::Prompt;

impl State {
    /// Whether the question is up: every key is then the panel's.
    #[must_use]
    pub fn asking(&self) -> bool {
        self.leaving
    }

    /// The question up, its buttons in the order of [`CloseAnswer::BUTTONS`].
    /// The keyboard starts on the save, or on Cancel once something else saved
    /// the file: Enter never writes over a version nobody read.
    #[must_use]
    pub fn question(&self, charts: Charts) -> Option<Prompt> {
        if !self.leaving {
            return None;
        }
        let label = |answer| match answer {
            CloseAnswer::Cancel => CLOSE_CANCEL.to_owned(),
            CloseAnswer::CloseWithoutSaving => CLOSE_WITHOUT_SAVING.to_owned(),
            CloseAnswer::Save => EXIT_SAVE_SCRIPT.to_owned(),
        };
        let save = CloseAnswer::BUTTONS.len() - 1;
        let start = if self.editor().saved_elsewhere() {
            0
        } else {
            save
        };
        Some(Prompt {
            id: "script_close".to_owned(),
            title: script_unsaved(self.name()),
            body: self.at_stake(charts).join("\n"),
            note: self.refused.as_deref().map(script_save_refused),
            buttons: CloseAnswer::BUTTONS.map(label).to_vec(),
            enter: Some(start),
            escape: 0,
        })
    }

    /// What saving the unsaved edits does, one sentence each.
    #[must_use]
    pub fn at_stake(&self, charts: Charts) -> Vec<String> {
        let mut lines = Vec::new();
        let on = charts.on;
        if let Some(errors) = self.errors() {
            lines.push(format!("It has {errors}."));
            let kept = "Charts keep the last version that worked.";
            lines.extend((on > 0).then(|| kept.to_owned()));
        } else if on > 0 {
            lines.push(format!("Saving updates {}.", charts_named(on)));
        }
        if self.editor().saved_elsewhere() {
            let elsewhere = "Saved by something else meanwhile. Saving replaces that version.";
            lines.push(elsewhere.to_owned());
        }
        lines
    }
}

/// The calls `answer` makes, each only once the one before it was accepted:
/// a refused save leaves the question up, with the reason.
pub(super) fn answered(state: &mut State, answer: CloseAnswer) -> Vec<Invoke> {
    if !state.leaving {
        return vec![];
    }
    state.leaving = answer == CloseAnswer::Save;
    let first = match answer {
        CloseAnswer::Cancel => return vec![],
        CloseAnswer::CloseWithoutSaving => EditorOperation::Discard,
        CloseAnswer::Save => EditorOperation::Save,
    };
    [first, EditorOperation::Close].map(by_hand).to_vec()
}
