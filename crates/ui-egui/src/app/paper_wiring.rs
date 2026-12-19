//! Paper's wiring: the window's lent calls convert into the paper owner (the
//! `trade.*` calls reach it through `WorkspaceLender`); the settings adapter
//! that tells every tab a ticket setting is the workspace runtime's.

pub(super) mod panel_effects;

pub(super) use quantick_shell_runtime::paper_account::{
    apply_journal_edit_across, follow_journals, journal_scope,
};

/// The paper settings' owner over the window's tabs.
pub(crate) type PaperSettingsAdapter<'a> =
    quantick_shell_runtime::workspace_runtime::PaperSettingsAdapter<'a, crate::shell::EguiShell>;
