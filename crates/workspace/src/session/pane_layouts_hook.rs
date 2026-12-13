//! The book's side of the `QUANTICK_PANE_LAYOUTS` launch hook: which layout
//! one pane address names, created empty when the book lacks it. The window
//! puts it on the pane, or tells a pane not built yet what to open on.

use super::LayoutSession;
use crate::canvas_layout::MAX_CONTEXT_PANES;
use crate::layout_document::{LayoutId, clean_name};

impl LayoutSession {
    /// The layout the hook's entry `name` at pane address `pane` names, and
    /// whether naming it created it. `None` leaves that pane on what it has:
    /// an empty entry, an address no canvas holds, or a name the book cannot
    /// take; the last two are logged.
    pub fn hook_layout(&mut self, pane: usize, name: &str) -> Option<(LayoutId, bool)> {
        let name = clean_name(name)?;
        // Checked before anything is created: an entry past the last address
        // a canvas can hold reaches no pane, and creating its layout first
        // would leave the name in the trader's book for a pane never set.
        if pane > MAX_CONTEXT_PANES {
            tracing::warn!(
                target: "quantick::workspace",
                schema_version = 1_u8,
                event_code = "PANE_LAYOUTS_HOOK_REFUSED",
                layout = %name,
                pane,
                action = "entry_ignored",
                "QUANTICK_PANE_LAYOUTS named a pane address no canvas has"
            );
            return None;
        }
        if let Some(layout) = self.book.by_name(&name) {
            return Some((layout.id, false));
        }
        match self.create(Some(&name)) {
            Ok(id) => Some((id, true)),
            Err(error) => {
                tracing::warn!(
                    target: "quantick::workspace",
                    schema_version = 1_u8,
                    event_code = "PANE_LAYOUTS_HOOK_REFUSED",
                    layout = %name,
                    %error,
                    action = "entry_ignored",
                    "QUANTICK_PANE_LAYOUTS could not create the layout"
                );
                None
            }
        }
    }
}

#[cfg(test)]
#[path = "pane_layouts_hook_tests.rs"]
mod pane_layouts_hook_tests;
