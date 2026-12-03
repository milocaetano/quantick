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
mod tests {
    use super::*;
    use crate::layout_document::{LayoutBook, MAX_LAYOUTS};

    #[test]
    fn a_hook_entry_names_creates_once_or_leaves_the_pane() {
        let mut session = LayoutSession::new(LayoutBook::default());
        let (first, first_id) = (
            session.book().active().name.clone(),
            session.book().active_id(),
        );
        let (made, created) = session.hook_layout(1, "  Flow   read ").unwrap();
        assert!(created, "a name the book lacks is created");
        assert_eq!(session.book().get(made).unwrap().name, "Flow read");
        let rows = [
            (
                "an existing name is found, not created",
                0,
                first.as_str(),
                Some((first_id, false)),
            ),
            (
                "a created name is found the second time",
                2,
                "Flow read",
                Some((made, false)),
            ),
            ("an empty entry leaves the pane", 0, "  ", None),
            (
                "an address past the canvas is refused",
                MAX_CONTEXT_PANES + 1,
                "Never",
                None,
            ),
        ];
        for (row, pane, name, expected) in rows {
            assert_eq!(session.hook_layout(pane, name), expected, "{row}");
        }
        assert!(
            session.book().by_name("Never").is_none(),
            "refused before creating"
        );
    }

    #[test]
    fn a_hook_entry_the_full_book_cannot_take_is_refused() {
        let mut session = LayoutSession::new(LayoutBook::default());
        while session.book().layouts().len() < MAX_LAYOUTS {
            let next = session.book().layouts().len();
            session.create(Some(&format!("L{next}"))).unwrap();
        }
        assert_eq!(session.hook_layout(0, "One more"), None);
        assert!(session.book().by_name("One more").is_none());
    }
}
