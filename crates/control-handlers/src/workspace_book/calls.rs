//! The workspace book as named calls: which workspace a tab uses, and the
//! saved recipes (`docs/ux/window-menu-and-workspace-tabs.md`). Each docks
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

use crate::wire::workspace::{BOOK_WRITE, MODULE_ID, TAB_CHANGE};
use quantick_control_host::authority::{
    DESK_PERMISSIONS, LAYOUT_PERMISSIONS, OBSERVE_PERMISSION_ID, READ, Spec, TAB_MODULE_ID,
    spec_descriptor,
};
use std::marker::PhantomData;

use quantick_control::error::ControlError;
use quantick_control::registry::{IdempotencyPolicy, RegistryError};
use quantick_control::wire::{ActorContext, WireU64};
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_stores::workspaces::{RenameOutcome, WorkspaceColour, WorkspaceRefusal};
use quantick_workspace::workspace_book::RevertOutcome;
use schemars::JsonSchema;
use serde::{Serialize, de::DeserializeOwned};

use super::shapes::*;
use super::{
    WorkspaceBookHost, WorkspaceOwner, autosave_journaled, book, close_tab, colour_journaled,
    colour_popover, colour_word, delete_journaled, manage, new_journaled, refused,
    rename_journaled, revert, save_as_journaled, save_result, save_to_journaled, switch,
    tab_on_book, unavailable, wires,
};
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::wire::readback::{EVERY_OPTIONAL_TEST, Readback, journal};
use crate::wire::workspace_colour::{
    ColourWarningDto, WORKSPACE_COLOUR_PALETTE, WORKSPACE_COLOUR_POPOVER,
    WorkspaceColourPaletteInput, WorkspaceColourPaletteResult, WorkspaceColourPopoverInput,
    WorkspaceColourPopoverResult,
};
use crate::wire::workspace_manage::{
    WORKSPACE_DELETE_UNDO, WORKSPACE_DIALOG_OPEN, WorkspaceDeleteUndoInput,
    WorkspaceDeleteUndoResult, WorkspaceDialogOpenInput, WorkspaceDialogOpenResult,
};

/// A workspace call: its spec, and what it runs on the book the host lends.
pub(super) trait BookCall {
    type Input: DeserializeOwned + JsonSchema;
    type Answer: Serialize + JsonSchema;

    const SPEC: BookSpec;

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
    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: C::SPEC.id,
            module: C::SPEC.module,
            title: C::SPEC.title,
            description: C::SPEC.description,
            permissions: match C::SPEC.tier {
                Tier::Arranges(_) => LAYOUT_PERMISSIONS,
                Tier::Writes(_) => DESK_PERMISSIONS,
                Tier::Reads => READS,
            },
            stale_input_safety: match C::SPEC.tier {
                Tier::Arranges(retry) | Tier::Writes(retry) => Some(retry),
                Tier::Reads => None,
            },
            posture: match C::SPEC.tier {
                Tier::Arranges(_) => TAB_CHANGE,
                Tier::Writes(_) => BOOK_WRITE,
                Tier::Reads => READ,
            },
            pagination: None,
        },
        event: None,
        replay: ReplayTrace::Excluded,
    };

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

/// A read an observer granted `observe.workspace` may make.
const READS: &[&str] = &[OBSERVE_PERMISSION_ID, "observe.workspace"];

/// What a workspace call publishes besides its two schemas.
pub(super) struct BookSpec {
    id: &'static str,
    module: &'static str,
    title: &'static str,
    description: &'static str,
    tier: Tier,
}

/// What a call asks for and what a repeat reaches: a transient change to a
/// tab's charts, a write to the book, or a read.
enum Tier {
    Arranges(&'static str),
    Writes(&'static str),
    Reads,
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

    const SPEC: BookSpec = BookSpec {
        id: TAB_WORKSPACE_SET_CAPABILITY_ID,
        module: TAB_MODULE_ID,
        title: "Put a tab on a workspace",
        description: "Switches one tab to a saved workspace: its charts, each chart's bar rule, indicators, layers and footprint style, as the workspace saved them; a rule or style it does not name stays the tab's. Drawings, anchored studies and the paper position stay with the market. A switch that would drop unsaved edits refuses with workspace.unsaved_edits, naming the workspace, the target, the tabs a save also changes and what changed, and changes nothing; edits discard drops them (dropped_edits true), and workspace.save_to first keeps them. Discover names with workspace.list.",
        tier: Tier::Arranges(
            "The call names the workspace it wants, so a repeat leaves the tab there, keeps any edits made since and answers changed false.",
        ),
    };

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

    const SPEC: BookSpec = BookSpec {
        id: WORKSPACE_SAVE_TO_CAPABILITY_ID,
        module: MODULE_ID,
        title: "Save a tab's edits to its workspace",
        description: "Writes the tab's edits into the workspace it uses and answers the other tabs that changed: the ones on that workspace without edits of their own. A tab with edits keeps them. Default refuses overwrite. Use workspace.save_as to keep its edits. Save also commits layout configuration (selection, count, names, pane geometry and timeframes). Drawing autosave and its saved snapshot are independent; Save never writes paused drawings.",
        tier: Tier::Writes("A repeat finds no edits, writes nothing and answers changed false."),
    };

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

    const SPEC: BookSpec = BookSpec {
        id: WORKSPACE_REVERT_CAPABILITY_ID,
        module: MODULE_ID,
        title: "Discard a tab's unsaved layout edits",
        description: "Puts the tab back on its workspace as saved: pane sizes, each chart's bar rule, chart type, indicators and layers; a bar rule the workspace does not name goes back to the one the tab opened with. Drawings, orders and other tabs are not touched, and nothing is written. The dropped edits are held for workspace.revert.undo until the workspace is saved or the tab switches workspace; each revert replaces the last. A tab without unsaved edits answers changed false.",
        tier: Tier::Arranges(
            "A repeat finds no edits and answers changed false; the held edits stay.",
        ),
    };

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

    const SPEC: BookSpec = BookSpec {
        id: WORKSPACE_REVERT_UNDO_CAPABILITY_ID,
        module: MODULE_ID,
        title: "Bring back the edits a revert dropped",
        description: "Puts back the unsaved edits the tab's last workspace.revert dropped, unsaved again. Answers changed false when there are none: nothing reverted, the workspace saved or the tab switched since, or the tab holds edits of its own since, which a revert drops first.",
        tier: Tier::Arranges("The held edits are taken once: a repeat answers changed false."),
    };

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

    const SPEC: BookSpec = BookSpec {
        id: WORKSPACE_SAVE_AS_CAPABILITY_ID,
        module: MODULE_ID,
        title: "Save a tab as a new workspace",
        description: "Makes a workspace of what the tab shows and puts the tab on it, in colour (a preset's name or #RRGGBB; left out, the next free colour). No other tab changes. An empty or taken name is refused with the reason; a colour another workspace holds is refused with workspace.colour_taken, never swapped on create; one that is neither with workspace.colour_invalid. The Save as new workspace dialog's Save; open it with workspace.dialog.open. Layout configuration is committed independently of drawings; paused drawings remain paused.",
        tier: Tier::Writes(
            "A repeat from the tab that made the name writes nothing and answers changed false.",
        ),
    };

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

    const SPEC: BookSpec = BookSpec {
        id: WORKSPACE_NEW_CAPABILITY_ID,
        module: MODULE_ID,
        title: "Make a new, empty workspace for a tab",
        description: "Creates a clean workspace with charts (1-8, default 1) and timeframe_ms (current time interval, otherwise 5m), on a generic Layout N. All charts use the chosen interval. Existing workspace edits are parked and restored when revisiting it; dropped_edits is false. Other tabs and market-owned drawings are preserved. An omitted or blank name requires an idempotency key and chooses Workspace N. An explicit name must be unique. Colour is a preset or #RRGGBB; omitted selects the next free color, and a held color is refused without swapping. Invalid choices are refused before mutation. The New workspace form's Create action; open and preview it with workspace.dialog.open.",
        tier: Tier::Writes(
            "Repeat the same payload and key to replay the original result. An explicit name also permits an unkeyed request; repeating it refuses with workspace.name_taken.",
        ),
    };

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

    const SPEC: BookSpec = BookSpec {
        id: WORKSPACE_AUTOSAVE_SET_CAPABILITY_ID,
        module: MODULE_ID,
        title: "Turn auto save layout changes on or off",
        description: "On, every layout edit on a tab is written into its workspace a second after it stops, and the clean tabs on that workspace follow; a tab reads as modified only while its copy is not in its workspace: a write that failed (retried each quiet second until another tab saves that workspace), a second tab on that workspace holding edits (one copy is written: of every tab there holding edits, the active tab's, else the lowest id's), or a copy a restart brought back differing. Such a tab holds its edits as with autosave off: autosave never writes it, and closing it, switching it or exiting asks. Off, a tab holds its edits, marked, until workspace.save_to, and closing it asks. Turning it on saves every tab holding edits at once, one per workspace (never one marked as above), and answers each save; when one fails the setting stays on, the setting and the saves that landed are journaled, and the call refuses with workspace.write_failed whose details name auto_save and the workspaces saved. The desk keeps the choice; the workspace snapshot reads it as auto_save. This choice controls workspace configuration only; drawing writes are controlled independently by chart.drawings.autosave.set.",
        tier: Tier::Writes(
            "The call names the state it wants, so a repeat answers changed false and writes only a save still owed, as after a failure.",
        ),
    };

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

    const SPEC: BookSpec = BookSpec {
        id: WORKSPACE_RENAME_CAPABILITY_ID,
        module: MODULE_ID,
        title: "Rename a workspace",
        description: "Renames a workspace; the tabs on it follow. Default cannot be renamed, and an empty or taken name is refused with the reason.",
        tier: Tier::Writes(
            "Naming the name it already has writes nothing and answers changed false.",
        ),
    };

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

    const SPEC: BookSpec = BookSpec {
        id: WORKSPACE_COLOUR_SET_CAPABILITY_ID,
        module: MODULE_ID,
        title: "Give a workspace a colour",
        description: "Gives a workspace a colour: one of the sixteen presets by name (cobalt, orchid, sky, violet, slate, fuchsia, petrol, lavender, ultramarine, mauve, denim, grape, ink, plum, ice, blossom) or a custom #RRGGBB. The open tab paints its symbol in it, the capsule its tint, border and left bar, and the workspace menu its row's and header's slot. No two workspaces hold identical colours (the same value in either theme): a colour another workspace holds is refused with workspace.colour_taken, its details listing the holders in owners and, for a single holder, the colour it would get in owner_would_get. With swap true a single holder takes this workspace's old colour, named in swapped_with and holder_colour; two or more holders, or a swap that would give the holder a colour a third workspace matches, are refused even with swap. A new workspace takes the next free colour and a deleted one frees its own. Read the colours with workspace.list or on each tab of workspace.summary. The answer's warnings list what the colour warns, none of which blocks: kind close (hard to tell from the named workspace's colour), near_buy, near_sell, or low_contrast (lost on the named theme's tab strip, dark or light). An applied custom colour becomes the palette's last custom colour (workspace.colour.palette). A name no workspace has is refused with workspace.unknown, a colour that is neither a preset nor #RRGGBB with workspace.colour_invalid.",
        tier: Tier::Writes(
            "Default is protected against direct changes and swaps. The call names the colour it wants, so a repeat answers changed false and writes nothing.",
        ),
    };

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

    const SPEC: BookSpec = BookSpec {
        id: WORKSPACE_LIST_CAPABILITY_ID,
        module: MODULE_ID,
        title: "List the workspaces",
        description: "Lists every saved workspace with a one-line summary (panes, intervals, indicator count), its colour and the open tabs using it, The immutable factory Default comes first. Which workspace a tab uses and whether it holds edits is also on each tab in workspace.summary.",
        tier: Tier::Reads,
    };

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

    const SPEC: BookSpec = BookSpec {
        id: TAB_CLOSE_CAPABILITY_ID,
        module: TAB_MODULE_ID,
        title: "Close a market tab",
        description: "Closes one tab. With autosave on an edit on its way is written first and it closes at once; a tab whose copy autosave did not write (marked) asks as held edits do. With autosave off and edits held, a call without save refuses with workspace.unsaved_edits, naming the workspace, the tabs a save also changes and what changed, and closes nothing; save true writes the edits first, save false drops them. The window's last tab refuses with workspace.last_tab before anything is saved or written.",
        tier: Tier::Writes(
            "A closed tab is gone, so a repeat names an unknown tab and is refused with workspace.unknown_tab; nothing else closes.",
        ),
    };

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

    const SPEC: BookSpec = BookSpec {
        id: WORKSPACE_DELETE_CAPABILITY_ID,
        module: MODULE_ID,
        title: "Delete a workspace",
        description: "Deletes a workspace and moves the tabs on it to Default. A tab with unsaved edits keeps them, marked Default •. Default cannot be deleted. For 10 seconds, until the answer's undo_until_unix_ms, workspace.delete.undo brings it back with its recipe, colour and tabs, as Manage workspaces' Undo does.",
        tier: Tier::Writes(
            "A repeat finds no such workspace and is refused with workspace.unknown; nothing is written.",
        ),
    };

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
