//! The form of a lock script's inputs over the watched locks: the rows that open
//! it, the frame's refresh and what its Apply sends as the trader's hand.
//!
//! Contract: the form is `ui-model`'s and the values the session's; what is here
//! keeps the two in step, so `ui-egui` only paints.
//! Owner: `quantick-shell-runtime`.

use quantick_control_handlers::lend::{Family, Lend};
use quantick_session::lock_watch::saved::WatchedLocks;
use quantick_session::tab_shell::TabShell;
use quantick_ui_model::lock_inputs_form::{LockInputsForm, LockRow, rows as listed};

use crate::hand_calls::Hand;
use crate::workspace_owners::WorkspaceOwners;

/// The open form's family.
pub struct LockForms;

impl Family for LockForms {
    type Lent<'a> = LockForm<'a>;
}

/// The watched locks and the form open over one of them.
pub struct LockForm<'a> {
    pub locks: &'a WatchedLocks,
    pub open: &'a mut Option<LockInputsForm>,
}

impl<'a, S: TabShell + 'static, C> From<WorkspaceOwners<'a, S, C>> for LockForm<'a> {
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        LockForm {
            locks: &owners.runtime.watched_locks,
            open: &mut owners.runtime.lock_inputs,
        }
    }
}

/// The rows of the Strategies tab.
pub fn rows<H: Lend<LockForms> + ?Sized>(host: &mut H) -> Vec<LockRow> {
    listed(host.lend().locks)
}

/// The open form as its lock is now, taken for one frame: [`settle`] puts it
/// back. One whose lock is gone is closed.
pub fn shown<H: Lend<LockForms> + ?Sized>(host: &mut H) -> Option<LockInputsForm> {
    let LockForm { locks, open } = host.lend();
    let mut form = open.take()?;
    form.refresh(locks).then_some(form)
}

/// Send what `form` holds when `apply` was pressed, and keep it for the next
/// frame while it is `open`.
pub fn settle<H: Hand + Lend<LockForms> + ?Sized>(
    host: &mut H,
    mut form: LockInputsForm,
    open: bool,
    apply: bool,
) {
    if apply {
        let refused = host.invoke(form.call()).err();
        form.answered(refused.map(|refused| refused.message));
    }
    if open {
        *host.lend().open = Some(form);
    }
}
