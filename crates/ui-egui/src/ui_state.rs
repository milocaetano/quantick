//! The window arrangement: the document is `quantick_stores::ui_state`; this
//! is where the window's own vocabulary meets the file's, and where the
//! divider's clamp is handed to the restore.

use crate::config::AppConfig;
pub use quantick_stores::ui_state::*;

pub(crate) use quantick_ui_model::tool_rail::rail_dock;

/// Application configuration and persistence effects over the shared document.
pub(crate) trait WorkspaceExt: Sized {
    #[must_use]
    fn restore(self, config: &AppConfig) -> Self;
    /// The named arrangement called `name`, if the file has one — for the
    /// tests that assert what actually reached the disk.
    #[cfg(test)]
    #[must_use]
    fn named(&self, name: &str) -> Option<&NamedArrangement>;
}
impl WorkspaceExt for Workspace {
    /// The saved workspace with every tab the live `config` can no longer open
    /// removed, and every out-of-range value brought back inside the domain
    /// its control enforces — the divider's own clamp, not a second copy of
    /// its range.
    fn restore(self, config: &AppConfig) -> Self {
        restore(self, config, crate::pane::clamp_pane_fraction)
    }

    #[cfg(test)]
    fn named(&self, name: &str) -> Option<&NamedArrangement> {
        self.saved.iter().find(|entry| entry.name == name)
    }
}
