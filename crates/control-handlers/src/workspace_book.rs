//! `tab.workspace.set` and the `workspace.*` calls, over the [`Workspaces`] family.
//!
//! The book decides; the window lends the book, writes it and redraws a tab. A
//! call that changed nothing answers `changed: false` and journals nothing. A
//! write that did not reach the disk restores the book and refuses with the
//! reason, so memory and file never disagree and a retry writes again.
//!
//! Rate class: a human or an agent acting on the window. Never per trade.

use quantick_control::{
    envelope::ActorContext,
    error::{ControlError, codes},
    wire::WireU64,
};
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::window_menu as text;
use quantick_control_wire::workspace::{MODULE_ID, WorkspaceColourDto, WorkspaceColourRow};
use quantick_engine::bar_registry::BarConfiguration;
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_session::close_queue::{
    CloseAnswer, CloseQuestion, CloseQueue, CloseScope, CloseStep,
};
use quantick_session::prompt::Prompt;
use quantick_session::workspace_menu::{NameDialogMode, WorkspaceCommand, WorkspaceMenuState};
use quantick_stores::workspaces::{
    ColourOutcome, ColourTaken, CreateOutcome, DeleteOutcome, RenameOutcome, SaveOutcome,
    SetOutcome, UnsavedEdits, Unsynced, WorkspaceBook, WorkspaceBookStore, WorkspaceColour,
    WorkspaceRecipe, WorkspaceRefusal,
};
use serde_json::{Value, json};

use crate::JournalAccess;
use crate::lend::Family;
use crate::owner_fault::OwnerFault;
use crate::tabs::TabDirectory;

mod calls;
pub mod colour_popover;
pub mod manage;
mod revert;
pub mod switch;
pub use calls::{READBACKS, register};
use quantick_control_wire::workspace_calls::*;
pub use switch::{menu_prompt, prompt_answer};

pub(crate) fn unavailable() -> ControlError {
    ControlError::invalid_request("the workspaces are unavailable")
}

/// Why a write of the workspaces or the desk did not reach the disk.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PersistError {
    /// The window lends no workspace book to write.
    #[error("the workspaces are unavailable")]
    WorkspacesUnavailable,
    /// The window lends no desk to write.
    #[error("the desk is unavailable")]
    DeskUnavailable,
    /// The write was attempted and failed, in the writer's words.
    #[error("{0}")]
    Failed(OwnerFault),
}

impl PersistError {
    /// A failed write, in the writer's `sentence`.
    #[must_use]
    pub fn failed(sentence: impl Into<String>) -> Self {
        Self::Failed(OwnerFault::new(sentence))
    }
}

/// The workspace book and the tabs its calls address: what the window lends
/// these calls. The defaults answer for a host without a book.
pub trait WorkspaceOwner: TabDirectory {
    /// The book and its file, which the three defaults below reach.
    fn workspace_store(&mut self) -> Option<&mut WorkspaceBookStore> {
        None
    }
    fn workspace_store_ref(&self) -> Option<&WorkspaceBookStore> {
        None
    }
    /// The book the open tabs live on.
    fn workspace_book(&mut self) -> Option<&mut WorkspaceBook> {
        self.workspace_store().map(WorkspaceBookStore::book_mut)
    }
    /// Write the recipes; `Err` is why nothing reached the disk.
    fn persist_workspace_book(&mut self) -> Result<(), PersistError> {
        (self.workspace_store_ref()).map_or(Err(PersistError::WorkspacesUnavailable), |store| {
            store
                .persist()
                .map_err(|error| PersistError::failed(error.to_string()))
        })
    }
    /// Put a recipe on a tab's charts. `told`: the trader discarded the tab's
    /// edits or undid that, so it wins over what other tabs there show.
    fn show_tab_recipe(&mut self, _tab: u64, _recipe: &WorkspaceRecipe, _told: bool) {}
    /// Rebind drawings after an owner change without replacing the tab's live recipe.
    fn follow_workspace_owner(&mut self, _tab: u64) {}
    /// Validate, then select a generic strip layout for a newly created workspace.
    fn creation_layout(&mut self, _tab: u64, _apply: bool) -> Result<(), OwnerFault> {
        Ok(())
    }
    /// The bar rule the tab's focused chart cuts at, which a workspace the
    /// tab creates starts from.
    fn focused_bar_spec(&self, _tab: u64) -> Option<BarConfiguration> {
        None
    }
    /// The book, for reading.
    fn workspace_book_ref(&self) -> Option<&WorkspaceBook> {
        self.workspace_store_ref().map(WorkspaceBookStore::book)
    }
    /// Commit layout configuration independently of drawing persistence.
    fn persist_workspace_layouts(&mut self) -> Result<bool, PersistError> {
        Ok(false)
    }
    /// The symbols of these tabs, in the order asked.
    fn tab_symbols(&self, _tabs: &[u64]) -> Vec<String> {
        Vec::new()
    }
    /// Write the desk's `auto_save`; `Err` is why nothing reached the disk.
    fn persist_workspace_autosave(&mut self, _on: bool) -> Result<(), PersistError> {
        Err(PersistError::DeskUnavailable)
    }
    /// The window's workspace menu, which the colour popover's call opens
    /// and acts on as a hand does, and whether the window paints in a dark
    /// theme: what a colour's value is read in.
    fn workspace_menu(&mut self) -> Option<(&mut WorkspaceMenuState, bool)> {
        None
    }
    /// The script open in the script panel, when the panel holds edits its
    /// file does not.
    fn unsaved_script(&self) -> Option<String> {
        None
    }
    /// Close a market tab; `false` when it is its window's last. With `close`
    /// false nothing closes and the answer says whether it would: asked
    /// before anything is saved or flushed, so the refusal writes nothing.
    fn close_market_tab(&mut self, _tab: u64, _close: bool) -> bool {
        false
    }
}

/// The workspace book family: every call borrows the window's
/// [`WorkspaceOwner`]; `None` for a host without workspaces, which answers
/// unavailable.
pub struct Workspaces;

impl Family for Workspaces {
    type Lent<'a> = Option<Box<dyn WorkspaceOwner + 'a>>;
}

/// Every workspace's colour in `book`, `Default` first, as the snapshot reads
/// them.
#[must_use]
pub fn colour_rows(book: &WorkspaceBook) -> Vec<WorkspaceColourRow> {
    let row = |row: quantick_stores::workspaces::WorkspaceListing| WorkspaceColourRow {
        colour: row.colour.into(),
        name: row.name,
    };
    book.list().into_iter().map(row).collect()
}

/// Who journals a change: the call's access and actor, or the trader's hand
/// at the window. `None` where the window has no control identity; the change
/// still lands, and nothing is journaled.
pub type Journal<'a, A> = Option<(&'a mut A, &'a ActorContext)>;

fn save_prompt_label(workspace: &str) -> String {
    if workspace == quantick_workspace::workspace_book::DEFAULT_WORKSPACE {
        text::SAVE_AS_DIALOG_TITLE.to_owned()
    } else {
        text::save_to_short_label(workspace)
    }
}

/// Carry out what a workspace row asked for, through the same steps the
/// control call takes, so a row leaves the call's journal row. Answers what
/// to tell the trader, naming the tabs.
pub fn apply_row_command<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    host: &mut H,
    mut to: Journal<'_, A>,
    menu: &mut WorkspaceMenuState,
    tab: u64,
    symbol: &str,
    command: WorkspaceCommand,
) -> Option<String> {
    if menu.open_create(&command, tab, host.workspace_book_ref()) {
        manage::fill_create(host, menu);
        return None;
    }
    let note = match command {
        WorkspaceCommand::Manage(intent) => return manage::act(host, &mut to, menu, intent),
        WorkspaceCommand::NameColour(intent) => {
            manage::name_colour(host, menu, intent);
            return None;
        }
        WorkspaceCommand::CreationTimeframe(ms) => {
            if let Some(dialog) = &mut menu.dialog {
                dialog.creation.timeframe_ms = ms;
            }
            return None;
        }
        WorkspaceCommand::CreationCharts(charts) => {
            if let Some(dialog) = &mut menu.dialog {
                dialog.creation.charts = charts;
            }
            return None;
        }
        WorkspaceCommand::BeginSaveAs | WorkspaceCommand::BeginNew => return None,
        WorkspaceCommand::BeginRename(from) => {
            menu.open_rename(tab, &from);
            return None;
        }
        WorkspaceCommand::BeginManage => {
            menu.open_manage(tab);
            return None;
        }
        WorkspaceCommand::SubmitDialog => {
            return submit_name_dialog(host, &mut to, menu, symbol);
        }
        WorkspaceCommand::CloseDialog => {
            menu.close_dialog();
            return None;
        }
        WorkspaceCommand::Close(scope, tabs) => {
            if menu.close.request(scope, tabs)
                && let Some(book) = host.workspace_book()
            {
                book.outvote_rivals();
            }
            return run_close(host, &mut to, &mut menu.close);
        }
        WorkspaceCommand::AnswerClose(answer) => {
            menu.close.answer(answer);
            return run_close(host, &mut to, &mut menu.close);
        }
        WorkspaceCommand::ScriptSaved(refusal) => {
            menu.close.script_saved(refusal);
            return run_close(host, &mut to, &mut menu.close);
        }
        WorkspaceCommand::Colour(intent) => {
            return colour_popover::act(host, &mut to, menu, tab, intent);
        }
        WorkspaceCommand::Set(name) => {
            switch::row(host, &mut to, &mut menu.switch, (tab, symbol), &name)
        }
        WorkspaceCommand::AnswerSwitch(answer) => {
            switch::answer(host, &mut to, &mut menu.switch, answer)
        }
        WorkspaceCommand::SaveTo => save_to_journaled(host, &mut to, tab).map(|saved| {
            saved.changed.then(|| {
                text::saved_toast(&saved.workspace, &host.tab_symbols(&saved.tabs_changed))
            })
        }),
        WorkspaceCommand::Revert => revert::revert_journaled(host, &mut to, tab).map(|_| None),
        WorkspaceCommand::UndoRevert => revert::undo_journaled(host, &mut to, tab).map(|_| None),
        WorkspaceCommand::SetAutosave(on) => {
            autosave_journaled(host, &mut to, on, tab).map(|(_, saved)| saved_notes(host, &saved))
        }
    };
    note.unwrap_or_else(|error| Some(error.message))
}

/// Enter on the name dialog: done and closed, or refused with the reason
/// under the field and the name still there.
fn submit_name_dialog<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    host: &mut H,
    to: &mut Journal<'_, A>,
    menu: &mut WorkspaceMenuState,
    symbol: &str,
) -> Option<String> {
    let dialog = menu.dialog.clone()?;
    let tab = dialog.tab;
    let colour = quantick_session::workspace_menu::chosen(&dialog);
    let outcome = match &dialog.mode {
        NameDialogMode::SaveAsNew => save_as_journaled(host, to, tab, (&dialog.name, colour))
            .map(|saved| Some(text::saved_as_toast(symbol, &saved.workspace))),
        NameDialogMode::New => manage::creation_colour(&dialog)
            .and_then(|colour| {
                new_journaled(host, to, tab, (&dialog.name, colour), dialog.creation)
            })
            .map(|made| Some(text::created_toast(symbol, &made.workspace))),
        NameDialogMode::Rename { from } => {
            rename_journaled(host, to, from, &dialog.name).map(|moved| {
                moved
                    .changed
                    .then(|| text::renamed_toast(from, &moved.workspace))
            })
        }
    };
    match outcome {
        Ok(message) => {
            menu.close_dialog();
            message
        }
        Err(error) => {
            menu.refuse(error.message);
            None
        }
    }
}

/// The reason, and the code a caller branches on. A tab still opening is
/// worth a retry, as [`tab_on_book`] answers it.
fn refused(refusal: &WorkspaceRefusal) -> ControlError {
    if let WorkspaceRefusal::TabOpening(tab) = refusal {
        return not_ready(*tab);
    }
    let mut error = ControlError::invalid_request(refusal.to_string());
    let mut details = json!({ "code": refusal.code() });
    if let WorkspaceRefusal::ColourTaken(taken) = refusal {
        details["owners"] = json!(taken.owners());
        if let ColourTaken::Held {
            owner_would_get, ..
        }
        | ColourTaken::SwapClashes {
            owner_would_get, ..
        } = taken
        {
            details["owner_would_get"] = json!(WorkspaceColourDto::from(*owner_would_get));
        }
    }
    error.context.details = Some(details);
    error
}

fn last_tab() -> ControlError {
    let mut error = ControlError::invalid_request("the window's last tab stays open");
    error.context.details = Some(json!({ "code": LAST_TAB_CODE }));
    error
}

fn code_of(error: &ControlError) -> Option<&Value> {
    error.context.details.as_ref()?.get("code")
}

fn write_failed(reason: impl ToString) -> ControlError {
    crate::call::write_failed(
        WRITE_FAILED_CODE,
        format!("the workspaces were not saved: {}", reason.to_string()),
    )
}

fn wires(tabs: &[u64]) -> Vec<WireU64> {
    tabs.iter().copied().map(WireU64::new).collect()
}

fn book<H: WorkspaceOwner + ?Sized>(app: &mut H) -> Result<&mut WorkspaceBook, ControlError> {
    app.workspace_book().ok_or_else(unavailable)
}

/// The tab a call names, on the book. An id no open tab has is refused with
/// `workspace.unknown_tab`. A tab the book has not adopted yet is
/// refused before anything changes: its panes are still being built, and a
/// workspace put on it now would be undone when the desk's word lands.
fn tab_on_book<H: WorkspaceOwner + ?Sized>(
    app: &mut H,
    tab_id: Option<WireU64>,
) -> Result<u64, ControlError> {
    let index = match tab_id {
        None => app.active_tab_index(),
        Some(id) => app
            .tab_position(id.get())
            .ok_or_else(|| refused(&WorkspaceRefusal::UnknownTab(id.get())))?,
    };
    let tab = app.tab_id_at(index);
    if book(app)?.tab_state(tab).is_some() {
        return Ok(tab);
    }
    Err(not_ready(tab))
}

fn not_ready(tab: u64) -> ControlError {
    let mut error = ControlError::known(
        codes::CAPABILITY_UNAVAILABLE,
        WorkspaceRefusal::TabOpening(tab).to_string(),
        true,
    );
    error.context.details = Some(json!({ "code": TAB_NOT_READY_CODE }));
    error
}

/// Run `change` on the book and write the result when it says it changed;
/// a write that fails restores the book.
fn written<H, T>(
    app: &mut H,
    change: impl FnOnce(&mut WorkspaceBook) -> Result<T, WorkspaceRefusal>,
    changed: impl FnOnce(&T) -> bool,
) -> Result<T, ControlError>
where
    H: WorkspaceOwner + ?Sized,
{
    let held = book(app)?;
    let before = held.clone();
    let outcome = change(held).map_err(|refusal| refused(&refusal))?;
    if changed(&outcome)
        && let Err(reason) = app.persist_workspace_book()
    {
        *book(app)? = before;
        return Err(write_failed(reason));
    }
    Ok(outcome)
}

/// Redraw each tab on the arrangement the book now holds for it.
fn show<H: WorkspaceOwner + ?Sized>(app: &mut H, tabs: &[u64]) -> Result<(), ControlError> {
    show_as(app, tabs, false)
}

/// [`show`], `told` as [`WorkspaceOwner::show_tab_recipe`] reads it.
fn show_as<H: WorkspaceOwner + ?Sized>(
    app: &mut H,
    tabs: &[u64],
    told: bool,
) -> Result<(), ControlError> {
    for tab in tabs {
        let copy = book(app)?.tab_copy(*tab).cloned();
        if let Some(copy) = copy {
            app.show_tab_recipe(*tab, &copy, told);
        }
    }
    Ok(())
}

/// Put a tab on a workspace and redraw it, journaling nothing: the call and
/// the window's rows reach it through one journaled step, so they cannot
/// disagree.
///
/// # Errors
/// No such tab or workspace, or no book.
pub fn set_tab_workspace<H: WorkspaceOwner + ?Sized>(
    app: &mut H,
    tab: u64,
    name: &str,
) -> Result<SetOutcome, ControlError> {
    let outcome = book(app)?
        .set(tab, name)
        .map_err(|refusal| refused(&refusal))?;
    if outcome.changed {
        show(app, &[tab])?;
    }
    Ok(outcome)
}

/// Write a tab's edits into its workspace and redraw the tabs that follow.
/// The recipe and layout configuration are saved together. Drawing persistence
/// is independent. A failed layout write restores the recipe; a failed recipe
/// write with autosave on marks the tab for retry.
///
/// # Errors
/// No such tab, no book, or a write failed and the book was restored.
pub fn save_tab_to<H: WorkspaceOwner + ?Sized>(
    app: &mut H,
    tab: u64,
) -> Result<SaveOutcome, ControlError> {
    let before = book(app)?.clone();
    // What its panes show, which every tab on the workspace shows.
    if let Some(store) = app.workspace_store() {
        store.take_shown_sets(tab);
    }
    let saved = written(app, |book| book.save_to(tab), |saved| saved.changed);
    if saved.as_ref().is_err_and(failed_write) {
        note_failed(app, tab);
    }
    let mut outcome = saved?;
    let wrote = commit_layouts_whole(app, before, outcome.changed)?;
    if outcome.changed {
        show(app, &outcome.tabs_changed)?;
    }
    outcome.changed |= wrote;
    Ok(outcome)
}

/// A failed layout write restores the recipe already written by this Save.
fn commit_layouts_whole<H: WorkspaceOwner + ?Sized>(
    app: &mut H,
    before: WorkspaceBook,
    recipe_written: bool,
) -> Result<bool, ControlError> {
    let mut error = match app.persist_workspace_layouts().map_err(write_failed) {
        Ok(wrote) => return Ok(wrote),
        Err(error) => error,
    };
    if recipe_written {
        restore_book(app, before, &mut error)?;
    }
    Err(error)
}

fn restore_book<H: WorkspaceOwner + ?Sized>(
    app: &mut H,
    before: WorkspaceBook,
    error: &mut ControlError,
) -> Result<(), ControlError> {
    *book(app)? = before;
    if let Err(reason) = app.persist_workspace_book() {
        error.message = format!(
            "{}; the workspaces file could not be put back either: {reason}",
            error.message
        );
    }
    Ok(())
}

/// A save of `tab` did not reach the disk: with autosave on it reads modified
/// until one does.
fn note_failed<H: WorkspaceOwner + ?Sized>(app: &mut H, tab: u64) {
    if let Some(book) = app.workspace_book().filter(|book| book.autosave()) {
        book.note_write_failed(tab);
    }
}

/// Save a new workspace and the current layout configuration.
///
/// # Errors
/// The name is refused, no such tab, no book, or a write failed.
pub fn save_tab_as<H: WorkspaceOwner + ?Sized>(
    app: &mut H,
    tab: u64,
    (name, colour): (&str, Option<WorkspaceColour>),
) -> Result<SaveOutcome, ControlError> {
    // Validate the name and colour before either configuration file is written.
    let before = book(app)?.clone();
    before
        .clone()
        .save_as_coloured(tab, name, colour)
        .map_err(|refusal| refused(&refusal))?;
    // What its panes show, held edits of the workspace's included.
    if let Some(store) = app.workspace_store() {
        store.take_shown_sets(tab);
    }
    let save = |book: &mut WorkspaceBook| book.save_as_coloured(tab, name, colour);
    let mut outcome = written(app, save, |saved| saved.changed)?;
    let wrote = commit_layouts_whole(app, before, outcome.changed)?;
    if outcome.changed {
        app.follow_workspace_owner(tab);
    }
    outcome.changed |= wrote;
    Ok(outcome)
}

/// Make a new, empty workspace, put the tab on it and redraw the tab.
///
/// # Errors
/// The name is refused, no such tab, no book, or the write failed.
pub fn new_tab_workspace<H: WorkspaceOwner + ?Sized>(
    app: &mut H,
    tab: u64,
    (name, colour): (&str, Option<WorkspaceColour>),
    creation: quantick_workspace::workspace_book::WorkspaceCreation,
) -> Result<CreateOutcome, ControlError> {
    manage::validate_creation(creation)?;
    let name = book(app)?
        .creation_name(name, colour)
        .map_err(|error| refused(&error))?;
    app.creation_layout(tab, false).map_err(crate::invalid)?;
    let before = book(app)?.clone();
    let create = |book: &mut WorkspaceBook| book.create_with(tab, &name, colour, creation);
    let outcome = written(app, create, |_| true)?;
    if let Err(reason) = app.creation_layout(tab, true) {
        let mut error = crate::invalid(reason);
        restore_book(app, before, &mut error)?;
        return Err(error);
    }
    show(app, &[tab])?;
    Ok(outcome)
}

/// With autosave on, write a tab's pending edit through before anything moves
/// it: a switch or a close never drops what autosave was about to save. Only
/// the copy autosave would write ([`WorkspaceBook::flushes`]): an outvoted or
/// failed copy is held edits, so a close asks and a switch drops it.
fn flush<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    tab: u64,
) -> Result<(), ControlError> {
    if book(app)?.flushes(tab) {
        save_to_journaled(app, to, tab)?;
    }
    Ok(())
}

/// Autosave's write-through for the tabs the frame found quiet (one per
/// workspace, as `quantick_workspace::book_upkeep::maintain` chose them),
/// journaled as the hand that edited. Answers the toasts: one only where
/// other tabs follow, or why a write failed, once: a failed tab reads
/// modified and the frame retries it each quiet second.
pub fn write_through<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    mut to: Journal<'_, A>,
    tabs: &[u64],
) -> Vec<String> {
    let mut notes = Vec::new();
    for tab in tabs {
        let known = app.workspace_book().and_then(|book| book.unsynced(*tab));
        match save_to_journaled(app, &mut to, *tab) {
            Ok(saved) => notes.extend(saved_notes(app, &[saved])),
            Err(error) if known == Some(Unsynced::Failed) && failed_write(&error) => {}
            Err(error) => notes.push(error.message),
        }
    }
    notes
}

fn failed_write(error: &ControlError) -> bool {
    code_of(error) == Some(&json!(WRITE_FAILED_CODE))
}

fn saved_notes<H: WorkspaceOwner + ?Sized>(app: &H, saved: &[SaveOutcome]) -> Option<String> {
    let notes: Vec<String> = saved
        .iter()
        .filter_map(|one| {
            text::autosaved_toast(&one.workspace, &app.tab_symbols(&one.tabs_changed))
        })
        .collect();
    (!notes.is_empty()).then(|| notes.join("; "))
}

/// What turning autosave on or off did, the saves included, even when one
/// failed: the journal and the answer name what landed.
#[derive(Debug)]
pub struct AutosaveOutcome {
    /// Whether the setting moved.
    pub changed: bool,
    /// The saves that reached the disk.
    pub saved: Vec<SaveOutcome>,
    /// The first save that did not; its tab reads modified and is retried.
    pub failed: Option<ControlError>,
}

/// Turn autosave on or off and write the desk. A desk write that fails takes
/// the choice back and changes nothing. Turning it on (or asking for on
/// again) saves every tab holding edits at once, one per workspace
/// ([`WorkspaceBook::autosave_winners`], `active` first): a tab outvoted
/// stays marked, and a save that fails marks its tab, which the frame
/// retries; the setting stays on and the saves that landed stand.
///
/// # Errors
/// No book, or the desk write failed: then nothing changed.
pub fn set_autosave<H: WorkspaceOwner + ?Sized>(
    app: &mut H,
    on: bool,
    active: u64,
) -> Result<AutosaveOutcome, ControlError> {
    let changed = book(app)?.set_autosave(on);
    if changed && let Err(reason) = app.persist_workspace_autosave(on) {
        book(app)?.set_autosave(!on);
        return Err(write_failed(reason));
    }
    let mut outcome = AutosaveOutcome {
        changed,
        saved: Vec::new(),
        failed: None,
    };
    if !on {
        return Ok(outcome);
    }
    let held = book(app)?;
    for tab in held.autosave_winners(&held.differing_tabs(), active) {
        match save_tab_to(app, tab) {
            Ok(saved) => outcome.saved.push(saved),
            Err(error) => {
                outcome.failed.get_or_insert(error);
            }
        }
    }
    if let Err(reason) = app.persist_workspace_layouts() {
        outcome.failed.get_or_insert(write_failed(reason));
    }
    Ok(outcome)
}

/// What closing a tab does with its held edits: `None` asks, and refuses with
/// [`UNSAVED_EDITS_CODE`] while it holds any; autosave on writes a pending
/// edit first, and asks for a copy it did not write.
///
/// # Errors
/// Edits held and no decision, no book, a failed save, or the last tab.
pub fn close_tab<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    tab: u64,
    save: Option<bool>,
) -> Result<Option<SaveOutcome>, ControlError> {
    // First: the tab that stays open writes and asks nothing.
    if !app.close_market_tab(tab, false) {
        return Err(last_tab());
    }
    flush(app, to, tab)?;
    let saved = match (close_question(app, tab), save) {
        (Some(asked), None) => return Err(unsaved(&asked)),
        (Some(_), Some(true)) => Some(save_to_journaled(app, to, tab)?),
        _ => None,
    };
    if !app.close_market_tab(tab, true) {
        return Err(last_tab());
    }
    journal(
        to,
        TAB_CLOSED_EVENT_KIND,
        json!({ "tab_id": WireU64::new(tab) }),
    );
    Ok(saved)
}

fn unsaved(asked: &CloseQuestion) -> ControlError {
    let CloseQuestion {
        workspace,
        changes,
        followers,
        ..
    } = asked;
    let keep = if workspace == quantick_workspace::workspace_book::DEFAULT_WORKSPACE {
        "Call workspace.save_as first to keep the edits".to_owned()
    } else {
        format!("Pass save true to save to {workspace}")
    };
    let mut error = ControlError::invalid_request(format!(
        "{} {keep}, or save false to close without saving.",
        text::close_prompt_body(workspace, changes, followers),
    ));
    error.context.details = Some(json!({ "code": UNSAVED_EDITS_CODE,
        "workspace": workspace, "followers": followers, "changes": changes }));
    error
}

/// The question closing `tab` asks: `None` when the tab holds no edits (with
/// autosave on, unless its copy is one autosave did not write). `tab.close`
/// refuses with this same question, so the call and the window's prompt
/// cannot disagree on when to ask.
pub fn close_question<H: WorkspaceOwner + ?Sized>(app: &mut H, tab: u64) -> Option<CloseQuestion> {
    let UnsavedEdits {
        workspace,
        followers,
        changes,
    } = app.workspace_book()?.unsaved_edits(tab)?;
    Some(CloseQuestion {
        tab,
        symbol: app.tab_symbols(&[tab]).pop().unwrap_or_default(),
        followers: app.tab_symbols(&followers),
        workspace,
        changes,
    })
}

/// The window's words for the question up: `Close WINZ26`, what changed and
/// who follows, then Cancel / Close without saving / Save to Scalp, with
/// Enter on the save and Esc on Cancel. An exit's question about the script
/// panel's edits answers the same three ways.
#[must_use]
pub fn close_prompt(queue: &CloseQueue) -> Option<Prompt> {
    if let Some(asked) = queue.script_question() {
        let label = |answer| match answer {
            CloseAnswer::Cancel => text::CLOSE_CANCEL.to_owned(),
            CloseAnswer::CloseWithoutSaving => text::CLOSE_WITHOUT_SAVING.to_owned(),
            CloseAnswer::Save => text::EXIT_SAVE_SCRIPT.to_owned(),
        };
        return Some(Prompt {
            id: "exit_script_prompt".to_owned(),
            title: text::EXIT_TITLE.to_owned(),
            body: text::exit_script_body(&asked.name),
            note: (asked.refusal.as_deref()).map(text::exit_script_refused),
            buttons: CloseAnswer::BUTTONS.map(label).to_vec(),
            enter: CloseAnswer::BUTTONS.len() - 1,
            escape: 0,
        });
    }
    let asked = queue.question()?;
    let label = |answer| match answer {
        CloseAnswer::Cancel => text::CLOSE_CANCEL.to_owned(),
        CloseAnswer::CloseWithoutSaving => text::CLOSE_WITHOUT_SAVING.to_owned(),
        CloseAnswer::Save => save_prompt_label(&asked.workspace),
    };
    Some(Prompt {
        id: format!("workspace_close_prompt_{}", asked.tab),
        title: text::close_prompt_title(&asked.symbol),
        body: text::close_prompt_body(&asked.workspace, &asked.changes, &asked.followers),
        note: None,
        buttons: CloseAnswer::BUTTONS.map(label).to_vec(),
        enter: CloseAnswer::BUTTONS.len() - 1,
        escape: 0,
    })
}

/// Carry a close as far as it goes without the trader: settle each tab that
/// asks nothing and stop at the first question. A step that fails ends the
/// close and answers why; the window's last tab staying open is no news, and
/// it asks nothing first: the close would refuse it, so no answer, Save
/// included, would be carried out.
fn run_close<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    queue: &mut CloseQueue,
) -> Option<String> {
    let tabs = queue.scope() == Some(CloseScope::Tabs);
    let ask = |app: &mut H, tab| {
        let stays = tabs && !app.close_market_tab(tab, false);
        if stays {
            None
        } else {
            close_question(app, tab)
        }
    };
    loop {
        let (tab, save, scope) = match queue.next(|tab| ask(app, tab)) {
            CloseStep::Settle { tab, save, scope } => (tab, save, scope),
            CloseStep::ReadScript => {
                queue.script_read(app.unsaved_script());
                continue;
            }
            _ => return None,
        };
        let settled = match scope {
            CloseScope::Tabs => close_tab(app, to, tab, save).map(drop),
            CloseScope::App => settle_in_place(app, to, tab, save),
        };
        if let Err(error) = settled {
            queue.abort();
            return (code_of(&error) != Some(&json!(LAST_TAB_CODE))).then_some(error.message);
        }
    }
}

/// Exit's settle, once every tab is answered (the queue defers them, so a
/// Cancel applies nothing): the tab stays in the desk for the next launch,
/// its edits written into its workspace or let go, and a pending autosave
/// written. Let go means the recipe copy too, so the desk keeps no edits
/// the trader dropped and the next launch opens the tab on its workspace.
fn settle_in_place<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    tab: u64,
    save: Option<bool>,
) -> Result<(), ControlError> {
    match save {
        Some(true) => save_to_journaled(app, to, tab).map(drop),
        Some(false) => {
            if book(app)?.discard_edits(tab) {
                show_as(app, &[tab], true)?;
            }
            Ok(())
        }
        None => flush(app, to, tab),
    }
}

/// Rename a workspace. Answers the name as stored and whether it moved.
///
/// # Errors
/// The name is refused, no book, or the write failed.
pub fn rename_workspace<H: WorkspaceOwner + ?Sized>(
    app: &mut H,
    name: &str,
    to: &str,
) -> Result<RenameOutcome, ControlError> {
    written(app, |book| book.rename(name, to), |moved| moved.changed)
}

/// Delete a workspace, moving its tabs to `Default` and redrawing the clean
/// ones; at `now_ms`, when told, an Undo can take it back for ten seconds.
///
/// # Errors
/// `Default`, no workspace has the name, no book, or the write failed.
pub fn delete_workspace<H: WorkspaceOwner + ?Sized>(
    app: &mut H,
    name: &str,
    now_ms: Option<i64>,
) -> Result<DeleteOutcome, ControlError> {
    let delete = |book: &mut WorkspaceBook| match now_ms {
        Some(now_ms) => book.delete_at(name, now_ms),
        None => book.delete(name),
    };
    let outcome = written(app, delete, |gone| gone.changed)?;
    if outcome.changed {
        show(app, &outcome.adopted)?;
    }
    Ok(outcome)
}

fn journal<A: JournalAccess>(to: &mut Journal<'_, A>, kind: &'static str, payload: Value) {
    if let Some((access, actor)) = to {
        access.record_event(NewEvent::by(MODULE_ID, kind, actor, payload));
    }
}

// The change and its journal row, once each: the call and the window's rows
// both land here, so a hand on the menu journals what a script would.

fn set_journaled<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    tab: u64,
    name: &str,
) -> Result<SetOutcome, ControlError> {
    flush(app, to, tab)?;
    let outcome = set_tab_workspace(app, tab, name)?;
    if outcome.changed {
        let payload = json!({ "tab_id": WireU64::new(tab), "workspace": name,
            "dropped_edits": outcome.dropped_edits });
        journal(to, TAB_WORKSPACE_SET_EVENT_KIND, payload);
    }
    Ok(outcome)
}

fn save_to_journaled<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    tab: u64,
) -> Result<SaveOutcome, ControlError> {
    let outcome = save_tab_to(app, tab)?;
    if outcome.changed {
        let payload =
            json!({ "workspace": outcome.workspace, "tabs_changed": wires(&outcome.tabs_changed) });
        journal(to, WORKSPACE_SAVED_EVENT_KIND, payload);
    }
    Ok(outcome)
}

fn save_as_journaled<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    tab: u64,
    asked: (&str, Option<WorkspaceColour>),
) -> Result<SaveOutcome, ControlError> {
    let outcome = save_tab_as(app, tab, asked)?;
    if outcome.changed {
        let payload = json!({ "workspace": outcome.workspace, "tabs_changed": [] });
        journal(to, WORKSPACE_SAVED_EVENT_KIND, payload);
    }
    Ok(outcome)
}

fn new_journaled<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    tab: u64,
    asked: (&str, Option<WorkspaceColour>),
    creation: quantick_workspace::workspace_book::WorkspaceCreation,
) -> Result<CreateOutcome, ControlError> {
    let outcome = new_tab_workspace(app, tab, asked, creation)?;
    let payload = json!({ "tab_id": WireU64::new(tab), "workspace": outcome.workspace,
        "dropped_edits": outcome.dropped_edits });
    journal(to, WORKSPACE_CREATED_EVENT_KIND, payload);
    Ok(outcome)
}

/// The setting and every save that landed are journaled, a failed save
/// included: the answer is then that save's error, its details naming the
/// setting as it now stands and the workspaces saved, as the journal does.
fn autosave_journaled<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    on: bool,
    active: u64,
) -> Result<(bool, Vec<SaveOutcome>), ControlError> {
    let AutosaveOutcome {
        changed,
        saved,
        failed,
    } = set_autosave(app, on, active)?;
    if changed {
        journal(
            to,
            WORKSPACE_AUTOSAVE_SET_EVENT_KIND,
            json!({ "auto_save": on }),
        );
    }
    for one in saved.iter().filter(|one| one.changed) {
        let payload =
            json!({ "workspace": one.workspace, "tabs_changed": wires(&one.tabs_changed) });
        journal(to, WORKSPACE_SAVED_EVENT_KIND, payload);
    }
    match failed {
        None => Ok((changed, saved)),
        Some(mut error) => {
            let landed: Vec<&str> = saved.iter().map(|one| one.workspace.as_str()).collect();
            let code = code_of(&error).cloned().unwrap_or(json!(WRITE_FAILED_CODE));
            error.context.details = Some(json!({ "code": code, "auto_save": on,
                "changed": changed, "saved": landed }));
            Err(error)
        }
    }
}

fn rename_journaled<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    name: &str,
    new_name: &str,
) -> Result<RenameOutcome, ControlError> {
    let outcome = rename_workspace(app, name, new_name)?;
    if outcome.changed {
        let payload = json!({ "from": name, "workspace": outcome.workspace });
        journal(to, WORKSPACE_RENAMED_EVENT_KIND, payload);
    }
    Ok(outcome)
}

/// Give a workspace a colour, taking it from its holder only with `swap`,
/// and write the book.
///
/// # Errors
/// No workspace has the name, the colour is held and `swap` is false, no
/// book, or the write failed.
pub fn set_workspace_colour<H: WorkspaceOwner + ?Sized>(
    app: &mut H,
    name: &str,
    colour: WorkspaceColour,
    swap: bool,
) -> Result<ColourOutcome, ControlError> {
    let set = |book: &mut WorkspaceBook| book.set_colour(name, colour, swap);
    written(app, set, |set| set.changed)
}

fn colour_journaled<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    name: &str,
    (colour, swap): (WorkspaceColour, bool),
) -> Result<ColourOutcome, ControlError> {
    let outcome = set_workspace_colour(app, name, colour, swap)?;
    if outcome.changed {
        let payload = json!({ "workspace": name, "colour": colour.key(),
            "swapped_with": outcome.swapped_with,
            "holder_colour": outcome.holder_colour.map(WorkspaceColour::key) });
        journal(to, WORKSPACE_COLOUR_SET_EVENT_KIND, payload);
    }
    Ok(outcome)
}

fn delete_journaled<H: WorkspaceOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    to: &mut Journal<'_, A>,
    name: &str,
    now_ms: Option<i64>,
) -> Result<DeleteOutcome, ControlError> {
    let outcome = delete_workspace(app, name, now_ms)?;
    if outcome.changed {
        let payload = json!({ "workspace": name, "moved": wires(&outcome.moved),
            "kept_edits": wires(&outcome.kept_edits) });
        journal(to, WORKSPACE_DELETED_EVENT_KIND, payload);
    }
    Ok(outcome)
}

/// A call's colour word: a preset's name or `#RRGGBB`; left out, none.
fn colour_word(word: Option<&str>) -> Result<Option<WorkspaceColour>, ControlError> {
    let Some(word) = word else { return Ok(None) };
    let invalid = || refused(&WorkspaceRefusal::ColourInvalid(word.to_owned()));
    WorkspaceColour::parse(word).ok_or_else(invalid).map(Some)
}

fn save_result(saved: SaveOutcome) -> WorkspaceSaveResult {
    WorkspaceSaveResult {
        workspace: saved.workspace,
        changed: saved.changed,
        tabs_changed: wires(&saved.tabs_changed),
    }
}

/// The UI behaviours these calls perform, joined into the matrix by the manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "tab.workspace.set",
        title: "Put a tab on a saved workspace",
        reach: "the capsule's workspace name, Ctrl+Shift+O",
        keys: &[
            (Source::Hotkey, "WORKSPACE_MENU_SHORTCUT"),
            (Source::ToolbarAction, "ToggleWorkspaceMenu"),
        ],
        mapping: Mapping::Capabilities(&["tab.workspace.set"]),
    },
    UiBehaviour {
        id: "workspace.save_to",
        title: "Save a tab's edits to its workspace",
        reach: "the capsule's floppy, its workspace menu, window menu, Save to, Ctrl+S",
        keys: &[
            (Source::ToolbarAction, "SaveWorkspace"),
            (Source::MenuEntry, "Save to workspace"),
            (Source::Hotkey, "SAVE_TO_WORKSPACE_SHORTCUT"),
        ],
        mapping: Mapping::Capabilities(&["workspace.save_to"]),
    },
    UiBehaviour {
        id: "workspace.revert",
        title: "Discard a tab's unsaved layout edits, back to its workspace as saved",
        reach: "the capsule's revert arrow, right of the floppy, while the tab holds edits",
        keys: &[(Source::ToolbarAction, "RevertWorkspace")],
        mapping: Mapping::Capabilities(&["workspace.revert"]),
    },
    UiBehaviour {
        id: "workspace.revert.undo",
        title: "Bring back the edits a revert dropped, until a save or a switch",
        reach: "the capsule's restore arrow, in the revert's slot after a revert",
        keys: &[(Source::ToolbarAction, "UndoRevertWorkspace")],
        mapping: Mapping::Capabilities(&["workspace.revert.undo"]),
    },
    UiBehaviour {
        id: "workspace.save_as",
        title: "Save a tab as a new workspace",
        reach: "window menu, Workspace, Save as new, or the capsule's workspace menu, Save as\u{2026}: \
                its dialog suggests a name and holds the palette on the next free colour",
        keys: &[
            (Source::MenuEntry, "Save as new\u{2026}"),
            (
                Source::Authored,
                "the dialog's name field, palette and Save are marks the dialog paints: listed \
                 in the scene as toolbar.name_dialog.colour.<key>",
            ),
        ],
        mapping: Mapping::Capabilities(&["workspace.dialog.open", "workspace.save_as"]),
    },
    UiBehaviour {
        id: "workspace.new",
        title: "Make a new, empty workspace for a tab",
        reach: "the capsule's workspace menu, New workspace\u{2026}, or Manage workspaces' footer: \
                its dialog suggests a name and holds the palette on the next free colour",
        keys: &[(Source::MenuEntry, "New workspace\u{2026}")],
        mapping: Mapping::Capabilities(&["workspace.dialog.open", "workspace.new"]),
    },
    UiBehaviour {
        id: "workspace.autosave.set",
        title: "Turn auto save layout changes on or off",
        reach: "the capsule's workspace menu, Auto save",
        keys: &[(Source::MenuEntry, "Auto save layout changes")],
        mapping: Mapping::Capabilities(&["workspace.autosave.set"]),
    },
    UiBehaviour {
        id: "workspace.rename",
        title: "Rename a workspace",
        reach: "window menu, Workspace, Rename, the capsule's workspace menu, Rename\u{2026}, or \
                inline in a Manage workspaces row (pencil, F2 or a double click)",
        keys: &[(Source::MenuEntry, "Rename workspace\u{2026}")],
        mapping: Mapping::Capabilities(&["workspace.rename"]),
    },
    UiBehaviour {
        id: "workspace.colour.set",
        title: "Give a workspace a colour, swapping with its holder only when asked",
        reach: "the capsule's workspace menu, the header swatch, or a row's chip in Manage workspaces",
        keys: &[(
            Source::Authored,
            "the header swatch's popover is marks the workspace menu paints: each swatch, Apply and Swap is listed in the scene as toolbar.workspace_menu.colour.<key>",
        )],
        mapping: Mapping::Capabilities(&["workspace.colour.set"]),
    },
    UiBehaviour {
        id: "workspace.list",
        title: "List the workspaces and the tabs using each",
        reach: "window menu, Workspace, whose list names each workspace",
        keys: &[(Source::MenuEntry, "Workspace")],
        mapping: Mapping::Capabilities(&["workspace.list"]),
    },
    UiBehaviour {
        id: "workspace.manage",
        title: "Open Manage workspaces: every workspace with its colour, name, tab count, \
                rename and delete",
        reach: "window menu, Workspace, Manage workspaces\u{2026}, or the capsule's workspace menu",
        keys: &[(Source::MenuEntry, "Manage workspaces\u{2026}")],
        mapping: Mapping::Capabilities(&["workspace.dialog.open", "workspace.list"]),
    },
    UiBehaviour {
        id: "workspace.manage.colour",
        title: "Recolour any workspace from its Manage row, swapping with the holder when asked",
        reach: "Manage workspaces, a row's colour chip or C on the chosen row",
        keys: &[(
            Source::Authored,
            "the chip and the palette under the row are marks the dialog paints: listed in the \
             scene as toolbar.manage_workspaces.<workspace>.chip and \
             toolbar.manage_workspaces.<workspace>.colour.<key>",
        )],
        mapping: Mapping::Capabilities(&["workspace.colour.set", "workspace.colour.palette"]),
    },
    UiBehaviour {
        id: "workspace.manage.rename",
        title: "Rename a workspace in its Manage row: Enter saves, Esc cancels",
        reach: "Manage workspaces, a row's pencil, F2 on the chosen row, or a double click on the name",
        keys: &[(
            Source::Authored,
            "the pencil and the field are marks the dialog paints: \
             toolbar.manage_workspaces.<workspace>.rename and .name",
        )],
        mapping: Mapping::Capabilities(&["workspace.rename"]),
    },
    UiBehaviour {
        id: "workspace.manage.delete",
        title: "Delete a workspace, confirmed in its row naming the tabs that go back to Default",
        reach: "Manage workspaces, a row's trash or Del on the chosen row, then Delete or Enter",
        keys: &[(
            Source::Authored,
            "the trash, Delete and Keep are marks the dialog paints: \
             toolbar.manage_workspaces.<workspace>.delete, .confirm and .keep",
        )],
        mapping: Mapping::Capabilities(&["workspace.delete"]),
    },
    UiBehaviour {
        id: "workspace.manage.undo",
        title: "Undo a workspace delete for 10 seconds: the workspace, its colour and its tabs",
        reach: "Manage workspaces, the deleted row's Undo or Ctrl+Z",
        keys: &[(
            Source::Authored,
            "the Undo row is marks the dialog paints: toolbar.manage_workspaces.<workspace>.undo",
        )],
        mapping: Mapping::Capabilities(&["workspace.delete.undo"]),
    },
    UiBehaviour {
        id: "workspace.colour.palette",
        title: "Read a workspace's palette: the presets, who holds each, the last custom colour",
        reach: "the capsule's workspace menu, the header swatch's popover",
        keys: &[(
            Source::Authored,
            "the popover is drawn from this model; its swatches are scene entries toolbar.workspace_menu.colour.<key>",
        )],
        mapping: Mapping::Capabilities(&["workspace.colour.palette"]),
    },
    UiBehaviour {
        id: "workspace.colour.popover",
        title: "Open the colour popover, pick a swatch, type a Custom colour and answer the swap question",
        reach: "the capsule's workspace menu, the header swatch",
        keys: &[(
            Source::Authored,
            "a press on the header swatch, a swatch, Custom\u{2026}, Apply, Swap or Cancel; arrows, Enter and Esc in the popover",
        )],
        mapping: Mapping::Capabilities(&["workspace.colour.popover"]),
    },
];

#[cfg(test)]
#[path = "workspace_book_tests.rs"]
mod workspace_book_tests;
