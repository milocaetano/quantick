//! The workspace book as named calls: which workspace a tab uses, and the
//! saved recipes. Each is a [`Call`] over a host that lends the
//! [`Workspaces`] family; a host that lends no book answers unavailable.
//!
//! A refusal carries `control.invalid_request` with the reason and a stable
//! `details.code`; a write that did not reach the disk carries
//! `control.capability_unavailable` with [`WRITE_FAILED_CODE`] and changes
//! nothing, as does a tab still opening, with [`TAB_NOT_READY_CODE`]. A tab id
//! no open tab has is refused with `workspace.unknown_tab`. A repeat answers
//! `changed: false` and journals nothing, bar a delete, which is refused with
//! `workspace.unknown`.

use quantick_control::error::ControlError;
use quantick_control::registry::{IdempotencyPolicy, RegistryError};
use quantick_control::wire::WireU64;
use quantick_control_host::actions::ActionRegistry;
use quantick_stores::workspaces::{RenameOutcome, WorkspaceColour, WorkspaceRefusal};
use quantick_workspace::workspace_book::RevertOutcome;

use super::{
    WorkspaceOwner, Workspaces, autosave_journaled, book, close_tab, colour_journaled,
    colour_popover, colour_word, delete_journaled, manage, new_journaled, refused,
    rename_journaled, revert, save_as_journaled, save_result, save_to_journaled, switch,
    tab_on_book, unavailable, wires,
};
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::Lend;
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

/// The book `host` lends for one call; unavailable when it lends none.
fn lent<H: Lend<Workspaces> + ?Sized>(
    host: &mut H,
) -> Result<Box<dyn WorkspaceOwner + '_>, ControlError> {
    Lend::<Workspaces>::lend(host).ok_or_else(unavailable)
}

/// `C` on a book a test holds, decoded and encoded as the dock does.
#[cfg(test)]
pub(super) fn on_book<C, O, A>(
    app: &mut O,
    access: &mut A,
    actor: &quantick_control::envelope::ActorContext,
    value: &serde_json::Value,
) -> Result<serde_json::Value, ControlError>
where
    C: for<'o> Call<held::Held<'o, O>>,
    O: WorkspaceOwner + ?Sized,
    A: JournalAccess,
{
    let mut cx = CallCx { actor, access };
    let input = crate::call::parse(value)?;
    crate::call::answer(&C::run(input, &mut held::Held(app), &mut cx)?)
}

#[cfg(test)]
#[path = "held_tests.rs"]
pub(super) mod held;

/// Outside the replay trace: none of these changes a market, and a recorded
/// call must not rewrite the trader's workspaces when a session re-runs.
///
/// # Errors
///
/// A capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Workspaces> + ?Sized,
    A: JournalAccess,
{
    dock_call::<TabWorkspaceSetInput, _, _>(registry)?;
    dock_call::<SaveTo, _, _>(registry)?;
    dock_call::<Revert, _, _>(registry)?;
    dock_call::<RevertUndo, _, _>(registry)?;
    dock_call::<WorkspaceSaveAsInput, _, _>(registry)?;
    dock_call::<WorkspaceNewInput, _, _>(registry)?;
    dock_call::<WorkspaceAutosaveInput, _, _>(registry)?;
    dock_call::<WorkspaceRenameInput, _, _>(registry)?;
    dock_call::<WorkspaceColourSetInput, _, _>(registry)?;
    dock_call::<WorkspaceListInput, _, _>(registry)?;
    dock_call::<TabCloseInput, _, _>(registry)?;
    dock_call::<WorkspaceDeleteInput, _, _>(registry)?;
    dock_call::<WorkspaceDeleteUndoInput, _, _>(registry)?;
    dock_call::<WorkspaceDialogOpenInput, _, _>(registry)?;
    dock_call::<WorkspaceColourPaletteInput, _, _>(registry)?;
    dock_call::<WorkspaceColourPopoverInput, _, _>(registry)
}

impl<H: Lend<Workspaces> + ?Sized> Call<H> for TabWorkspaceSetInput {
    type Input = Self;
    type Answer = TabWorkspaceSetResult;

    const SPEC: CallSpec = CallSpec::untraced(TAB_WORKSPACE_SET);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TabWorkspaceSetResult, ControlError> {
        let mut app = lent(host)?;
        let app = &mut *app;
        let tab = tab_on_book(app, input.tab_id)?;
        let to = &mut Some((&mut *cx.access, cx.actor));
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

impl<H: Lend<Workspaces> + ?Sized> Call<H> for SaveTo {
    type Input = WorkspaceTabInput;
    type Answer = WorkspaceSaveResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_SAVE_TO);

    fn run<A: JournalAccess>(
        input: WorkspaceTabInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceSaveResult, ControlError> {
        let mut app = lent(host)?;
        let app = &mut *app;
        let tab = tab_on_book(app, input.tab_id)?;
        save_to_journaled(app, &mut Some((&mut *cx.access, cx.actor)), tab).map(save_result)
    }
}

pub(super) struct Revert;

impl<H: Lend<Workspaces> + ?Sized> Call<H> for Revert {
    type Input = WorkspaceTabInput;
    type Answer = WorkspaceRevertResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_REVERT);

    fn run<A: JournalAccess>(
        input: WorkspaceTabInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceRevertResult, ControlError> {
        let mut app = lent(host)?;
        let app = &mut *app;
        let tab = tab_on_book(app, input.tab_id)?;
        let outcome = revert::revert_journaled(app, &mut Some((&mut *cx.access, cx.actor)), tab)?;
        Ok(revert_result(tab, outcome))
    }
}

pub(super) struct RevertUndo;

impl<H: Lend<Workspaces> + ?Sized> Call<H> for RevertUndo {
    type Input = WorkspaceTabInput;
    type Answer = WorkspaceRevertResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_REVERT_UNDO);

    fn run<A: JournalAccess>(
        input: WorkspaceTabInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceRevertResult, ControlError> {
        let mut app = lent(host)?;
        let app = &mut *app;
        let tab = tab_on_book(app, input.tab_id)?;
        let outcome = revert::undo_journaled(app, &mut Some((&mut *cx.access, cx.actor)), tab)?;
        Ok(revert_result(tab, outcome))
    }
}

impl<H: Lend<Workspaces> + ?Sized> Call<H> for WorkspaceSaveAsInput {
    type Input = Self;
    type Answer = WorkspaceSaveResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_SAVE_AS);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceSaveResult, ControlError> {
        let mut app = lent(host)?;
        let app = &mut *app;
        let colour = colour_word(input.colour.as_deref())?;
        let tab = tab_on_book(app, input.tab_id)?;
        let named = (input.name.as_str(), colour);
        let outcome = save_as_journaled(app, &mut Some((&mut *cx.access, cx.actor)), tab, named)?;
        Ok(WorkspaceSaveResult {
            workspace: outcome.workspace,
            changed: outcome.changed,
            tabs_changed: Vec::new(),
        })
    }
}

impl<H: Lend<Workspaces> + ?Sized> Call<H> for WorkspaceNewInput {
    type Input = Self;
    type Answer = WorkspaceNewResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_NEW);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceNewResult, ControlError> {
        let mut app = lent(host)?;
        let app = &mut *app;
        let colour = colour_word(input.colour.as_deref())?;
        let tab = tab_on_book(app, input.tab_id)?;
        let mut creation = manage::initial_creation(app, tab);
        if let Some(ms) = input.timeframe_ms {
            creation.timeframe_ms = ms.get();
        }
        if let Some(charts) = input.charts {
            creation.charts = charts;
        }
        let to = &mut Some((&mut *cx.access, cx.actor));
        let outcome = new_journaled(app, to, tab, (&input.name, colour), creation)?;
        Ok(WorkspaceNewResult {
            tab_id: WireU64::new(tab),
            workspace: outcome.workspace,
            dropped_edits: outcome.dropped_edits,
        })
    }
}

impl<H: Lend<Workspaces> + ?Sized> Call<H> for WorkspaceAutosaveInput {
    type Input = Self;
    type Answer = WorkspaceAutosaveResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_AUTOSAVE_SET);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceAutosaveResult, ControlError> {
        let mut app = lent(host)?;
        let app = &mut *app;
        let Self { on } = input;
        let active = app.tab_id_at(app.active_tab_index());
        let (changed, saved) =
            autosave_journaled(app, &mut Some((&mut *cx.access, cx.actor)), on, active)?;
        Ok(WorkspaceAutosaveResult {
            auto_save: on,
            changed,
            saved: saved.into_iter().map(save_result).collect(),
        })
    }
}

impl<H: Lend<Workspaces> + ?Sized> Call<H> for WorkspaceRenameInput {
    type Input = Self;
    type Answer = WorkspaceRenameResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_RENAME);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceRenameResult, ControlError> {
        let mut app = lent(host)?;
        let app = &mut *app;
        let Self { name, to } = input;
        let RenameOutcome { workspace, changed } =
            rename_journaled(app, &mut Some((&mut *cx.access, cx.actor)), &name, &to)?;
        Ok(WorkspaceRenameResult { workspace, changed })
    }
}

impl<H: Lend<Workspaces> + ?Sized> Call<H> for WorkspaceColourSetInput {
    type Input = Self;
    type Answer = WorkspaceColourSetResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_COLOUR_SET);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceColourSetResult, ControlError> {
        let mut app = lent(host)?;
        let app = &mut *app;
        let Self { name, colour, swap } = input;
        let invalid = || refused(&WorkspaceRefusal::ColourInvalid(colour.clone()));
        let picked = WorkspaceColour::parse(&colour).ok_or_else(invalid)?;
        let outcome = colour_journaled(
            app,
            &mut Some((&mut *cx.access, cx.actor)),
            &name,
            (picked, swap),
        )?;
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

impl<H: Lend<Workspaces> + ?Sized> Call<H> for WorkspaceListInput {
    type Input = Self;
    type Answer = WorkspaceListResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_LIST);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceListResult, ControlError> {
        let mut app = lent(host)?;
        let app = &mut *app;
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

impl<H: Lend<Workspaces> + ?Sized> Call<H> for TabCloseInput {
    type Input = Self;
    type Answer = TabCloseResult;

    const SPEC: CallSpec = CallSpec::untraced(TAB_CLOSE);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TabCloseResult, ControlError> {
        let mut app = lent(host)?;
        let app = &mut *app;
        let Self { tab_id, save } = input;
        let tab = tab_on_book(app, tab_id)?;
        let saved = close_tab(app, &mut Some((&mut *cx.access, cx.actor)), tab, save)?;
        Ok(TabCloseResult {
            tab_id: WireU64::new(tab),
            saved: saved.map(save_result),
        })
    }
}

impl<H: Lend<Workspaces> + ?Sized> Call<H> for WorkspaceDeleteInput {
    type Input = Self;
    type Answer = WorkspaceDeleteResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_DELETE);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceDeleteResult, ControlError> {
        let mut app = lent(host)?;
        let app = &mut *app;
        let Self { name } = input;
        let now_ms = Some(cx.actor.requested_at_unix_ms);
        let outcome = delete_journaled(app, &mut Some((&mut *cx.access, cx.actor)), &name, now_ms)?;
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

impl<H: Lend<Workspaces> + ?Sized> Call<H> for WorkspaceDeleteUndoInput {
    type Input = Self;
    type Answer = WorkspaceDeleteUndoResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_DELETE_UNDO);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceDeleteUndoResult, ControlError> {
        manage::undo_call(&mut *lent(host)?, cx, input)
    }
}

impl<H: Lend<Workspaces> + ?Sized> Call<H> for WorkspaceDialogOpenInput {
    type Input = Self;
    type Answer = WorkspaceDialogOpenResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_DIALOG_OPEN);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceDialogOpenResult, ControlError> {
        manage::dialog_open(&mut *lent(host)?, cx, input)
    }
}

impl<H: Lend<Workspaces> + ?Sized> Call<H> for WorkspaceColourPaletteInput {
    type Input = Self;
    type Answer = WorkspaceColourPaletteResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_COLOUR_PALETTE);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceColourPaletteResult, ControlError> {
        colour_popover::palette_read(&mut *lent(host)?, input)
    }
}

impl<H: Lend<Workspaces> + ?Sized> Call<H> for WorkspaceColourPopoverInput {
    type Input = Self;
    type Answer = WorkspaceColourPopoverResult;

    const SPEC: CallSpec = CallSpec::untraced(WORKSPACE_COLOUR_POPOVER);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<WorkspaceColourPopoverResult, ControlError> {
        colour_popover::popover_call(&mut *lent(host)?, cx, input)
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
