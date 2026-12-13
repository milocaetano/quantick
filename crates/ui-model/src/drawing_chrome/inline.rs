use super::{Drawing, DrawingEdit};
use quantick_chart_interaction::pane::PaneSide;

/// The editor's state: at most one open edit.
#[derive(Default)]
pub struct InlineEditor {
    edit: Option<DrawingEdit>,
}

impl InlineEditor {
    /// Which note is being typed, by index alone — what a second operator
    /// reads to know the keyboard belongs to an object.
    pub fn editing_index(&self) -> Option<usize> {
        self.edit.as_ref().map(|edit| edit.index)
    }

    /// The full target, which is what every pane needs to stand exactly one
    /// object down: an index alone names a different object on each pane.
    pub fn target(&self) -> Option<(u64, PaneSide, usize)> {
        self.edit
            .as_ref()
            .map(|edit| (edit.tab, edit.side, edit.index))
    }

    /// Open the editor on this object.
    ///
    /// Refused for an object that holds no words or is locked: a locked
    /// object's geometry and content are both protected, and an editor that
    /// opened and then dropped every keystroke would be worse than none.
    pub fn begin(&mut self, tab: u64, side: PaneSide, index: usize, drawing: &Drawing) -> bool {
        if drawing.locked || !drawing.tool.holds_text() {
            return false;
        }
        // Typing is one edit: the note as it stands is kept here and recorded
        // when the editor closes, so undo takes back the note, not the last
        // letter of it.
        self.edit = Some(DrawingEdit {
            tab,
            side,
            index,
            before: drawing.clone(),
        });
        true
    }

    /// Close the editor, handing back what the undo history is owed — on the
    /// pane the note actually lives on, which is not necessarily the one in
    /// front when it closes.
    pub fn end(&mut self) -> Option<DrawingEdit> {
        self.edit.take()
    }
}

#[cfg(test)]
#[path = "inline_tests.rs"]
mod inline_tests;
