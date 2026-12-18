//! The workspace book as named calls: which workspace a tab uses, and the
//! saved recipes. Each docks
//! through [`crate::call::Call`] and reaches the book through
//! [`WorkspaceBookHost::workspaces`]; a host that lends none answers
//! unavailable.
//!
//! A refusal carries `control.invalid_request` with the reason and a stable
//! `details.code`; a write that did not reach the disk carries
//! `control.capability_unavailable` with [`WRITE_FAILED_CODE`] and changes
//! nothing, as does a tab still opening, with [`TAB_NOT_READY_CODE`]. A tab id
//! no open tab has is refused with `workspace.unknown_tab`. A repeat answers
//! `changed: false` and journals nothing, bar a delete, which is refused with
//! `workspace.unknown`.

use quantick_control_host::authority::{Spec, spec_descriptor};
use std::marker::PhantomData;

use quantick_control::envelope::ActorContext;
use quantick_control::error::ControlError;
use quantick_control::registry::{IdempotencyPolicy, RegistryError};
use quantick_control::wire::WireU64;
use quantick_control_host::actions::ActionRegistry;
use quantick_stores::workspaces::{RenameOutcome, WorkspaceColour, WorkspaceRefusal};
use quantick_workspace::workspace_book::RevertOutcome;
use schemars::JsonSchema;
use serde::{Serialize, de::DeserializeOwned};

use super::{
    WorkspaceBookHost, WorkspaceOwner, autosave_journaled, book, close_tab, colour_journaled,
    colour_popover, colour_word, delete_journaled, manage, new_journaled, refused,
    rename_journaled, revert, save_as_journaled, save_result, save_to_journaled, switch,
    tab_on_book, unavailable, wires,
};
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use quantick_control_wire::readback::{EVERY_OPTIONAL_TEST, Readback, journal};
use quantick_control_wire::workspace_calls::*;
use quantick_control_wire::workspace_colour::{
    ColourWarningDto, WORKSPACE_COLOUR_PALETTE, WORKSPACE_COLOUR_POPOVER,
    WorkspaceColourPaletteInput, WorkspaceColourPaletteResult, WorkspaceColourPopoverInput,
    WorkspaceColourPopoverResult,
};
use quantick_control_wire::workspace_manage::{
    WORKSPACE_DELETE_UNDO, WORKSPACE_DIALOG_OPEN, WorkspaceDeleteUndoInput,
    WorkspaceDeleteUndoResult, WorkspaceDialogOpenInput, WorkspaceDialogOpenResult,
};

/// A workspace call: its spec, and what it runs on the book the host lends.
pub(super) trait BookCall {
    type Input: DeserializeOwned + JsonSchema;
    type Answer: Serialize + JsonSchema;

    const SPEC: Spec;

    /// Run the call on the lent book, journaling what changed as `actor`.
    ///
    /// # Errors
    ///
    /// The refusal, in words a caller can correct.
    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: Self::Input,
        app: &mut O,
        access: &mut A,
        actor: &ActorContext,
    ) -> Result<Self::Answer, ControlError>;
}

/// The call a workspace call docks as: it borrows the host's book for the
/// one call.
struct Book<C>(PhantomData<C>);

impl<H: WorkspaceBookHost + ?Sized, C: BookCall> Call<H> for Book<C> {
    type Input = C::Input;
    type Answer = C::Answer;

    /// Outside the replay trace, journaling its own events only when
    /// something changed.
    const SPEC: CallSpec = CallSpec::untraced(C::SPEC);

    fn run<A: JournalAccess>(
        input: C::Input,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<C::Answer, ControlError> {
        let mut app = host.workspaces().ok_or_else(unavailable)?;
        C::run(input, &mut *app, cx.access, cx.actor)
    }
}

/// `C` on a book a test holds, decoded and encoded as the dock does.
#[cfg(test)]
pub(super) fn on_book<C: BookCall, O: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut O,
    access: &mut A,
    actor: &ActorContext,
    value: &serde_json::Value,
) -> Result<serde_json::Value, ControlError> {
    crate::call::answer(&C::run(crate::call::parse(value)?, app, access, actor)?)
}

/// A registered entry point for `handler` that reaches the host's
/// [`WorkspaceOwner`] through [`WorkspaceBookHost::workspaces`]; a host that
/// lends none answers unavailable.
macro_rules! through_workspaces {
    ($handler:path) => {
        |app, access, actor, value| match app.workspaces() {
            Some(mut host) => $handler(&mut *host, access, actor, value),
            None => Err(unavailable()),
        }
    };
}

/// Outside the replay trace: none of these changes a market, and a recorded
/// call must not rewrite the trader's workspaces when a session re-runs. Each
/// call reaches the book through [`WorkspaceBookHost::workspaces`].
///
/// # Errors
///
/// A capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: WorkspaceBookHost + ?Sized,
    A: JournalAccess,
{
    dock_call::<Book<TabWorkspaceSetInput>, _, _>(registry)?;
    dock_call::<Book<SaveTo>, _, _>(registry)?;
    dock_call::<Book<Revert>, _, _>(registry)?;
    dock_call::<Book<RevertUndo>, _, _>(registry)?;
    dock_call::<Book<WorkspaceSaveAsInput>, _, _>(registry)?;
    dock_call::<Book<WorkspaceNewInput>, _, _>(registry)?;
    dock_call::<Book<WorkspaceAutosaveInput>, _, _>(registry)?;
    dock_call::<Book<WorkspaceRenameInput>, _, _>(registry)?;
    dock_call::<Book<WorkspaceColourSetInput>, _, _>(registry)?;
    dock_call::<Book<WorkspaceListInput>, _, _>(registry)?;
    dock_call::<Book<TabCloseInput>, _, _>(registry)?;
    dock_call::<Book<WorkspaceDeleteInput>, _, _>(registry)?;
    registry.register_outside_replay(
        spec_descriptor::<WorkspaceDeleteUndoInput, WorkspaceDeleteUndoResult>(
            &WORKSPACE_DELETE_UNDO,
        ),
        through_workspaces!(manage::undo_call),
    )?;
    registry.register_outside_replay(
        spec_descriptor::<WorkspaceDialogOpenInput, WorkspaceDialogOpenResult>(
            &WORKSPACE_DIALOG_OPEN,
        ),
        through_workspaces!(manage::dialog_open),
    )?;
    registry.register_outside_replay(
        spec_descriptor::<WorkspaceColourPaletteInput, WorkspaceColourPaletteResult>(
            &WORKSPACE_COLOUR_PALETTE,
        ),
        through_workspaces!(colour_popover::palette_read),
    )?;
    registry.register_outside_replay(
        spec_descriptor::<WorkspaceColourPopoverInput, WorkspaceColourPopoverResult>(
            &WORKSPACE_COLOUR_POPOVER,
        ),
        through_workspaces!(colour_popover::popover_call),
    )
}

impl BookCall for TabWorkspaceSetInput {
    type Input = Self;
    type Answer = TabWorkspaceSetResult;

    const SPEC: Spec = TAB_WORKSPACE_SET;

    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: Self,
        app: &mut O,
        access: &mut A,
        actor: &ActorContext,
    ) -> Result<TabWorkspaceSetResult, ControlError> {
        let tab = tab_on_book(app, input.tab_id)?;
        let to = &mut Some((access, actor));
        let outcome = switch::by_call(app, to, tab, &input.name, input.edits)?;
        Ok(TabWorkspaceSetResult {
            tab_id: WireU64::new(tab),
            workspace: input.name,
            changed: outcome.changed,
            dropped_edits: outcome.dropped_edits,
        })
    }
}

pub(super) struct SaveTo;

impl BookCall for SaveTo {
    type Input = WorkspaceTabInput;
    type Answer = WorkspaceSaveResult;

    const SPEC: Spec = WORKSPACE_SAVE_TO;

    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: WorkspaceTabInput,
        app: &mut O,
        access: &mut A,
        actor: &ActorContext,
    ) -> Result<WorkspaceSaveResult, ControlError> {
        let tab = tab_on_book(app, input.tab_id)?;
        save_to_journaled(app, &mut Some((access, actor)), tab).map(save_result)
    }
}

pub(super) struct Revert;

impl BookCall for Revert {
    type Input = WorkspaceTabInput;
    type Answer = WorkspaceRevertResult;

    const SPEC: Spec = WORKSPACE_REVERT;

    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: WorkspaceTabInput,
        app: &mut O,
        access: &mut A,
        actor: &ActorContext,
    ) -> Result<WorkspaceRevertResult, ControlError> {
        let tab = tab_on_book(app, input.tab_id)?;
        let outcome = revert::revert_journaled(app, &mut Some((access, actor)), tab)?;
        Ok(revert_result(tab, outcome))
    }
}

pub(super) struct RevertUndo;

impl BookCall for RevertUndo {
    type Input = WorkspaceTabInput;
    type Answer = WorkspaceRevertResult;

    const SPEC: Spec = WORKSPACE_REVERT_UNDO;

    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: WorkspaceTabInput,
        app: &mut O,
        access: &mut A,
        actor: &ActorContext,
    ) -> Result<WorkspaceRevertResult, ControlError> {
        let tab = tab_on_book(app, input.tab_id)?;
        let outcome = revert::undo_journaled(app, &mut Some((access, actor)), tab)?;
        Ok(revert_result(tab, outcome))
    }
}

impl BookCall for WorkspaceSaveAsInput {
    type Input = Self;
    type Answer = WorkspaceSaveResult;

    const SPEC: Spec = WORKSPACE_SAVE_AS;

    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: Self,
        app: &mut O,
        access: &mut A,
        actor: &ActorContext,
    ) -> Result<WorkspaceSaveResult, ControlError> {
        let colour = colour_word(input.colour.as_deref())?;
        let tab = tab_on_book(app, input.tab_id)?;
        let named = (input.name.as_str(), colour);
        let outcome = save_as_journaled(app, &mut Some((access, actor)), tab, named)?;
        Ok(WorkspaceSaveResult {
            workspace: outcome.workspace,
            changed: outcome.changed,
            tabs_changed: Vec::new(),
        })
    }
}

impl BookCall for WorkspaceNewInput {
    type Input = Self;
    type Answer = WorkspaceNewResult;

    const SPEC: Spec = WORKSPACE_NEW;

    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: Self,
        app: &mut O,
        access: &mut A,
        actor: &ActorContext,
    ) -> Result<WorkspaceNewResult, ControlError> {
        let colour = colour_word(input.colour.as_deref())?;
        let tab = tab_on_book(app, input.tab_id)?;
        let mut creation = manage::initial_creation(app, tab);
        if let Some(ms) = input.timeframe_ms {
            creation.timeframe_ms = ms.get();
        }
        if let Some(charts) = input.charts {
            creation.charts = charts;
        }
        let to = &mut Some((access, actor));
        let outcome = new_journaled(app, to, tab, (&input.name, colour), creation)?;
        Ok(WorkspaceNewResult {
            tab_id: WireU64::new(tab),
            workspace: outcome.workspace,
            dropped_edits: outcome.dropped_edits,
        })
    }
}

impl BookCall for WorkspaceAutosaveInput {
    type Input = Self;
    type Answer = WorkspaceAutosaveResult;

    const SPEC: Spec = WORKSPACE_AUTOSAVE_SET;

    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: Self,
        app: &mut O,
        access: &mut A,
        actor: &ActorContext,
    ) -> Result<WorkspaceAutosaveResult, ControlError> {
        let Self { on } = input;
        let active = app.tab_id_at(app.active_tab_index());
        let (changed, saved) = autosave_journaled(app, &mut Some((access, actor)), on, active)?;
        Ok(WorkspaceAutosaveResult {
            auto_save: on,
            changed,
            saved: saved.into_iter().map(save_result).collect(),
        })
    }
}

impl BookCall for WorkspaceRenameInput {
    type Input = Self;
    type Answer = WorkspaceRenameResult;

    const SPEC: Spec = WORKSPACE_RENAME;

    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: Self,
        app: &mut O,
        access: &mut A,
        actor: &ActorContext,
    ) -> Result<WorkspaceRenameResult, ControlError> {
        let Self { name, to } = input;
        let RenameOutcome { workspace, changed } =
            rename_journaled(app, &mut Some((access, actor)), &name, &to)?;
        Ok(WorkspaceRenameResult { workspace, changed })
    }
}

impl BookCall for WorkspaceColourSetInput {
    type Input = Self;
    type Answer = WorkspaceColourSetResult;

    const SPEC: Spec = WORKSPACE_COLOUR_SET;

    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: Self,
        app: &mut O,
        access: &mut A,
        actor: &ActorContext,
    ) -> Result<WorkspaceColourSetResult, ControlError> {
        let Self { name, colour, swap } = input;
        let invalid = || refused(&WorkspaceRefusal::ColourInvalid(colour.clone()));
        let picked = WorkspaceColour::parse(&colour).ok_or_else(invalid)?;
        let outcome = colour_journaled(app, &mut Some((access, actor)), &name, (picked, swap))?;
        let book = app.workspace_book_ref().ok_or_else(unavailable)?;
        let found = quantick_stores::workspaces::palette::warnings(book, &name, picked);
        Ok(WorkspaceColourSetResult {
            warnings: found.iter().map(ColourWarningDto::from).collect(),
            workspace: outcome.workspace,
            colour: picked.into(),
            changed: outcome.changed,
            swapped_with: outcome.swapped_with,
            holder_colour: outcome.holder_colour.map(Into::into),
        })
    }
}

impl BookCall for WorkspaceListInput {
    type Input = Self;
    type Answer = WorkspaceListResult;

    const SPEC: Spec = WORKSPACE_LIST;

    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: Self,
        app: &mut O,
        _access: &mut A,
        _actor: &ActorContext,
    ) -> Result<WorkspaceListResult, ControlError> {
        let Self {} = input;
        let book_ref = book(app)?;
        let workspaces = book_ref
            .list()
            .into_iter()
            .map(|row| WorkspaceEntry {
                tabs: wires(&row.tabs),
                summary: book_ref.summary(&row.name),
                colour: Some(row.colour.into()),
                name: row.name,
            })
            .collect();
        Ok(WorkspaceListResult { workspaces })
    }
}

impl BookCall for TabCloseInput {
    type Input = Self;
    type Answer = TabCloseResult;

    const SPEC: Spec = TAB_CLOSE;

    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: Self,
        app: &mut O,
        access: &mut A,
        actor: &ActorContext,
    ) -> Result<TabCloseResult, ControlError> {
        let Self { tab_id, save } = input;
        let tab = tab_on_book(app, tab_id)?;
        let saved = close_tab(app, &mut Some((access, actor)), tab, save)?;
        Ok(TabCloseResult {
            tab_id: WireU64::new(tab),
            saved: saved.map(save_result),
        })
    }
}

impl BookCall for WorkspaceDeleteInput {
    type Input = Self;
    type Answer = WorkspaceDeleteResult;

    const SPEC: Spec = WORKSPACE_DELETE;

    fn run<O: WorkspaceOwner + ?Sized, A: JournalAccess>(
        input: Self,
        app: &mut O,
        access: &mut A,
        actor: &ActorContext,
    ) -> Result<WorkspaceDeleteResult, ControlError> {
        let Self { name } = input;
        let now_ms = Some(actor.requested_at_unix_ms);
        let outcome = delete_journaled(app, &mut Some((access, actor)), &name, now_ms)?;
        if let Some(mut menu) = app.workspace_menu().map(|(menu, _)| std::mem::take(menu)) {
            manage::note_deleted(app, &mut menu, &name, &outcome);
            *app.workspace_menu().ok_or_else(unavailable)?.0 = menu;
        }
        Ok(WorkspaceDeleteResult {
            changed: outcome.changed,
            moved: wires(&outcome.moved),
            kept_edits: wires(&outcome.kept_edits),
            undo_until_unix_ms: app
                .workspace_book_ref()
                .and_then(|book| book.undo_until(&name)),
        })
    }
}

fn revert_result(tab: u64, outcome: RevertOutcome) -> WorkspaceRevertResult {
    WorkspaceRevertResult {
        tab_id: WireU64::new(tab),
        workspace: outcome.workspace,
        changed: outcome.changed,
    }
}

/// A call whose journal event, after a pre-call cursor, shows it landed.
const fn optional(
    capability: &'static str,
    event: &'static str,
    field: &'static str,
    applied_when: &'static str,
) -> Readback {
    journal(
        capability,
        IdempotencyPolicy::Optional,
        event,
        field,
        applied_when,
        &[EVERY_OPTIONAL_TEST],
    )
}

/// How a client reconciles an interrupted call.
pub const READBACKS: &[Readback] = &[
    optional(
        TAB_WORKSPACE_SET_CAPABILITY_ID,
        TAB_WORKSPACE_SET_EVENT_KIND,
        "payload.workspace",
        "an event after the pre-call cursor names the requested workspace",
    )
    .replays_stateful(),
    optional(
        WORKSPACE_SAVE_TO_CAPABILITY_ID,
        WORKSPACE_SAVED_EVENT_KIND,
        "payload.workspace",
        "an event after the pre-call cursor names the tab's workspace",
    )
    .replays_stateful(),
    optional(
        WORKSPACE_REVERT_CAPABILITY_ID,
        WORKSPACE_REVERTED_EVENT_KIND,
        "payload.workspace",
        "an event after the pre-call cursor names the tab's workspace",
    )
    .replays_stateful(),
    optional(
        WORKSPACE_REVERT_UNDO_CAPABILITY_ID,
        WORKSPACE_REVERT_UNDONE_EVENT_KIND,
        "payload.workspace",
        "an event after the pre-call cursor names the tab's workspace",
    )
    .replays_stateful(),
    optional(
        WORKSPACE_SAVE_AS_CAPABILITY_ID,
        WORKSPACE_SAVED_EVENT_KIND,
        "payload.workspace",
        "an event after the pre-call cursor names the new workspace",
    )
    .replays_stateful(),
    optional(
        WORKSPACE_NEW_CAPABILITY_ID,
        WORKSPACE_CREATED_EVENT_KIND,
        "payload.workspace",
        "an event after the pre-call cursor names the new workspace",
    )
    .replays_stateful(),
    optional(
        WORKSPACE_AUTOSAVE_SET_CAPABILITY_ID,
        WORKSPACE_AUTOSAVE_SET_EVENT_KIND,
        "payload.auto_save",
        "an event after the pre-call cursor carries the requested state",
    )
    .replays_stateful(),
    optional(
        WORKSPACE_RENAME_CAPABILITY_ID,
        WORKSPACE_RENAMED_EVENT_KIND,
        "payload.workspace",
        "an event after the pre-call cursor carries the new name",
    )
    .replays_stateful(),
    optional(
        WORKSPACE_COLOUR_SET_CAPABILITY_ID,
        WORKSPACE_COLOUR_SET_EVENT_KIND,
        "payload.colour",
        "an event after the pre-call cursor gives the workspace the requested colour's word",
    )
    .replays_stateful(),
    optional(
        TAB_CLOSE_CAPABILITY_ID,
        TAB_CLOSED_EVENT_KIND,
        "payload.tab_id",
        "an event after the pre-call cursor names the closed tab",
    )
    .replays_stateful(),
    optional(
        WORKSPACE_DELETE_CAPABILITY_ID,
        WORKSPACE_DELETED_EVENT_KIND,
        "payload.workspace",
        "an event after the pre-call cursor names the deleted workspace",
    )
    .replays_stateful(),
];
