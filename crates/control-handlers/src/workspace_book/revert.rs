//! `workspace.revert` and `workspace.revert.undo`: a tab's unsaved layout
//! back to its workspace as saved, and back again. The book decides; the
//! window redraws the tab. The capsule's buttons land here too, so a hand
//! journals what a script would.

use quantick_control::error::ControlError;
use quantick_control::wire::WireU64;
use quantick_workspace::workspace_book::RevertOutcome;
use serde_json::json;

use super::{
    Journal, WORKSPACE_REVERT_UNDONE_EVENT_KIND, WORKSPACE_REVERTED_EVENT_KIND, WorkspaceOwner,
    book, journal, refused, show_as,
};
use crate::JournalAccess;

pub(super) fn revert_journaled<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    tab: u64,
) -> Result<RevertOutcome, ControlError> {
    let outcome = book(app)?
        .revert(tab)
        .map_err(|refusal| refused(&refusal))?;
    landed(app, to, tab, &outcome, WORKSPACE_REVERTED_EVENT_KIND)?;
    Ok(outcome)
}

pub(super) fn undo_journaled<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    tab: u64,
) -> Result<RevertOutcome, ControlError> {
    let outcome = (book(app)?.undo_revert(tab)).map_err(|refusal| refused(&refusal))?;
    landed(app, to, tab, &outcome, WORKSPACE_REVERT_UNDONE_EVENT_KIND)?;
    Ok(outcome)
}

/// Redraw and journal a change; a call that changed nothing does neither.
fn landed<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    tab: u64,
    outcome: &RevertOutcome,
    kind: &'static str,
) -> Result<(), ControlError> {
    if outcome.changed {
        show_as(app, &[tab], true)?;
        let payload = json!({ "tab_id": WireU64::new(tab), "workspace": outcome.workspace });
        journal(to, kind, payload);
    }
    Ok(())
}
