//! The workspace's pending context pane documents, consumed as panes are built.
use crate::arrangement_document::SavedPaneStyle;
#[derive(Debug, Default)]
pub struct ContextOpening {
    pub layouts: Vec<Option<u64>>,
    pub styles: Vec<SavedPaneStyle>,
}
impl ContextOpening {
    pub fn set_styles(&mut self, styles: &[SavedPaneStyle], existing_contexts: usize) {
        self.styles = styles
            .iter()
            .filter(|entry| entry.pane_index > existing_contexts)
            .cloned()
            .collect();
    }
    pub fn take_style(&mut self, pane_index: usize) -> Option<SavedPaneStyle> {
        let index = self
            .styles
            .iter()
            .position(|entry| entry.pane_index == pane_index)?;
        Some(self.styles.remove(index))
    }
}

#[cfg(test)]
#[path = "context_opening_tests.rs"]
mod context_opening_tests;
