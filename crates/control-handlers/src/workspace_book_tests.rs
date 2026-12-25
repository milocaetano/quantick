//! The workspace calls through a fake window: changes reach the book and the
//! charts once, a repeat answers no change, a failed write leaves nothing.

use quantick_stores::workspaces::DEFAULT_WORKSPACE;
use serde_json::json;

use super::calls::{Revert, RevertUndo, SaveTo, on_book};
use super::*;
use crate::test_support::{FakeAccess, FakeWindow};
use quantick_stores::market_settings::{self, DrawingKey, MarketSettings, MarketSettingsStore};

struct FakeHost {
    book: WorkspaceBook,
    tabs: Vec<u64>,
    writes: usize,
    write_fails: bool,
    shown: Vec<u64>,
    /// Those of `shown` on the trader's own word.
    told: Vec<u64>,
    followed: Vec<u64>,
    desk_writes: Vec<bool>,
    closed: Vec<u64>,
    /// The broker holds something on this tab's asset.
    held: Option<u64>,
    market: Option<MarketSettingsStore>,
    layout_writes: usize,
    layout_fails: bool,
    /// The workspaces file takes this many more writes, then refuses.
    book_writes_left: Option<usize>,
    /// The book as the workspaces file last took it.
    persisted: Option<WorkspaceBook>,
    /// The script the script panel holds edits of.
    unsaved_script: Option<String>,
}

crate::test_support::fake_tab_directory!(FakeHost, |host| host.tabs);

impl WorkspaceOwner for FakeHost {
    fn unsaved_script(&self) -> Option<String> {
        self.unsaved_script.clone()
    }
    fn workspace_book(&mut self) -> Option<&mut WorkspaceBook> {
        Some(&mut self.book)
    }
    fn workspace_book_ref(&self) -> Option<&WorkspaceBook> {
        Some(&self.book)
    }
    fn persist_workspace_book(&mut self) -> Result<(), PersistError> {
        if self.write_fails || self.book_writes_left == Some(0) {
            return Err(PersistError::failed("saving is off"));
        }
        if let Some(left) = self.book_writes_left.as_mut() {
            *left -= 1;
        }
        self.writes += 1;
        self.persisted = Some(self.book.clone());
        Ok(())
    }
    fn show_tab_recipe(&mut self, tab: u64, _recipe: &WorkspaceRecipe, told: bool) {
        self.shown.push(tab);
        self.told.extend(told.then_some(tab));
    }
    fn follow_workspace_owner(&mut self, tab: u64) {
        self.followed.push(tab);
    }
    fn tab_symbols(&self, tabs: &[u64]) -> Vec<String> {
        tabs.iter().map(|tab| format!("SYM{tab}")).collect()
    }
    fn persist_workspace_autosave(&mut self, on: bool) -> Result<(), PersistError> {
        if self.write_fails {
            return Err(PersistError::failed("saving is off"));
        }
        self.desk_writes.push(on);
        Ok(())
    }
    fn tab_leave_block(&self, tab: u64) -> Option<String> {
        (self.held == Some(tab)).then(|| format!("SYM{tab} is held"))
    }
    fn close_market_tab(&mut self, tab: u64, close: bool) -> bool {
        if self.tabs.len() < 2 || !close {
            return self.tabs.len() >= 2;
        }
        self.tabs.retain(|open| *open != tab);
        self.closed.push(tab);
        true
    }
    fn persist_workspace_layouts(&mut self) -> Result<bool, PersistError> {
        if self.layout_fails {
            return Err(PersistError::failed("the disk is full"));
        }
        self.layout_writes += 1;
        Ok(false)
    }
}

/// Two open tabs the book has adopted, autosave off so an edit is held.
fn parts() -> (FakeHost, FakeAccess, ActorContext) {
    let (mut host, access, actor) = autosaving();
    host.book.set_autosave(false);
    (host, access, actor)
}

/// Put both tabs on the same editable recipe for save and follower cases.
fn share_editable_workspace(host: &mut FakeHost) {
    host.book.save_as(1, "Shared").unwrap();
    host.book.set(2, "Shared").unwrap();
}

/// Two open tabs on a book whose configuration autosave was explicitly enabled.
fn autosaving() -> (FakeHost, FakeAccess, ActorContext) {
    let mut book = WorkspaceBook::default();
    book.set_autosave(true);
    book.open_tab(1);
    book.open_tab(2);
    let host = FakeHost {
        book,
        tabs: vec![1, 2],
        writes: 0,
        write_fails: false,
        shown: Vec::new(),
        told: Vec::new(),
        followed: Vec::new(),
        desk_writes: Vec::new(),
        closed: Vec::new(),
        held: None,
        market: None,
        layout_writes: 0,
        layout_fails: false,
        book_writes_left: None,
        persisted: None,
        unsaved_script: None,
    };
    (host, FakeAccess::with_budget(0), FakeWindow::assistant())
}

fn edit(host: &mut FakeHost, tab: u64) {
    edit_to(host, tab, "heatmap");
}

fn edit_to(host: &mut FakeHost, tab: u64, style: &str) {
    let edited = {
        let mut recipe = WorkspaceRecipe::default();
        recipe.set_setting(0, "footprint_style", None, style.into());
        recipe
    };
    host.book.observe(tab, &edited).unwrap();
}

/// A tab the window opened but the book has not adopted: its panes are still
/// being built, and a workspace put on it now would be undone by the desk.
#[test]
fn a_tab_not_yet_adopted_is_refused_retryably_and_nothing_changes() {
    let (mut host, mut access, actor) = parts();
    host.tabs.push(3);
    let before = host.book.clone();
    let value = json!({ "tab_id": "3", "name": "Default" });
    let error =
        on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(error.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
    assert!(error.retryable);
    assert_eq!(detail(&error), TAB_NOT_READY_CODE);
    let value = json!({ "tab_id": "3", "name": "Scalp" });
    on_book::<WorkspaceSaveAsInput, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(host.book, before, "the book never met the tab");
    assert!(host.book.tab_state(3).is_none());
    assert_eq!((host.writes, access.events.len()), (0, 0));
}

/// Tab ids travel as strings in results, so a journal reader gets the same.
#[test]
fn journal_rows_carry_tab_ids_as_strings() {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let value = json!({ "tab_id": "2", "name": "Scalp" });
    on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    edit(&mut host, 1);
    on_book::<SaveTo, _, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    on_book::<WorkspaceDeleteInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let field = |kind: &str, name: &str| {
        access
            .events
            .iter()
            .find(|event| event.kind.as_str() == kind)
            .map(|event| event.payload[name].clone())
            .unwrap()
    };
    assert_eq!(field(TAB_WORKSPACE_SET_EVENT_KIND, "tab_id"), json!("2"));
    assert_eq!(
        field(WORKSPACE_DELETED_EVENT_KIND, "moved"),
        json!(["1", "2"])
    );
    let saves: Vec<_> = access
        .events
        .iter()
        .filter(|event| event.kind.as_str() == WORKSPACE_SAVED_EVENT_KIND)
        .map(|event| event.payload["tabs_changed"].clone())
        .collect();
    assert_eq!(saves, [json!([]), json!(["2"])]);
}

/// The dialog, the call and the toast read one cleaned name; a rename to the
/// same name closes the dialog and says nothing.
#[test]
fn the_rename_dialog_toasts_the_stored_name_and_nothing_for_a_no_op() {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let mut menu = WorkspaceMenuState::default();
    menu.open_rename(1, "Scalp");
    menu.dialog.as_mut().unwrap().name = "  The   open ".to_owned();
    let note = apply_row_command(
        &mut host,
        Some((&mut access, &actor)),
        &mut menu,
        1,
        "WINV26",
        WorkspaceCommand::SubmitDialog,
    );
    assert_eq!(note, Some(text::renamed_toast("Scalp", "The open")));
    assert!(menu.dialog.is_none());
    menu.open_rename(1, "The open");
    menu.dialog.as_mut().unwrap().name = " The open".to_owned();
    let note = apply_row_command(
        &mut host,
        Some((&mut access, &actor)),
        &mut menu,
        1,
        "WINV26",
        WorkspaceCommand::SubmitDialog,
    );
    assert_eq!(note, None, "no toast for a rename that moved nothing");
    assert!(menu.dialog.is_none());
}

/// The journal rows a run left, as module, kind and payload.
fn rows(access: &FakeAccess) -> Vec<(String, String, Value)> {
    let row = |event: &NewEvent| {
        let module = event.module_id.as_str().to_owned();
        (
            module,
            event.kind.as_str().to_owned(),
            event.payload.clone(),
        )
    };
    access.events.iter().map(row).collect()
}

/// A hand on the `⋮` rows and a script on the calls leave one journal: a
/// menu switch is `tab.workspace.set`'s row and a menu delete
/// `workspace.delete`'s, payload for payload.
#[test]
fn a_menu_set_and_delete_journal_the_rows_the_calls_do() {
    let (mut by_call, mut call_access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut by_call,
        &mut call_access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let value = json!({ "tab_id": "2", "name": "Scalp" });
    on_book::<TabWorkspaceSetInput, _, _>(&mut by_call, &mut call_access, &actor, &value).unwrap();
    on_book::<WorkspaceDeleteInput, _, _>(
        &mut by_call,
        &mut call_access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();

    let (mut by_hand, mut hand_access, hand) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut by_hand,
        &mut hand_access,
        &hand,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let mut menu = WorkspaceMenuState::default();
    menu.open_manage(2);
    use quantick_session::manage_workspaces::ManageIntent::{Arm, Delete};
    let now_ms = actor.requested_at_unix_ms;
    for (command, says) in [
        (WorkspaceCommand::Set("Scalp".to_owned()), true),
        (WorkspaceCommand::Manage(Arm("Scalp".to_owned())), false),
        (WorkspaceCommand::Manage(Delete { now_ms }), true),
    ] {
        let journal = Some((&mut hand_access, &hand));
        let note = apply_row_command(&mut by_hand, journal, &mut menu, 2, "WDOV26", command);
        assert_eq!(note.is_some(), says, "each change says so");
    }

    let kinds: Vec<_> = rows(&call_access).into_iter().map(|row| row.1).collect();
    assert_eq!(
        kinds,
        [
            WORKSPACE_SAVED_EVENT_KIND,
            TAB_WORKSPACE_SET_EVENT_KIND,
            WORKSPACE_DELETED_EVENT_KIND
        ]
    );
    assert_eq!(rows(&hand_access), rows(&call_access));
    assert_eq!(by_hand.book, by_call.book, "and the same book after");
}

/// A window without a control identity has no journal; the row still lands.
#[test]
fn a_menu_row_without_a_journal_still_changes_the_book() {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let mut menu = WorkspaceMenuState::default();
    let none: Journal<'_, FakeAccess> = None;
    let command = WorkspaceCommand::Set("Scalp".to_owned());
    apply_row_command(&mut host, none, &mut menu, 2, "WDOV26", command);
    assert_eq!(host.book.tab_state(2).unwrap().workspace, "Scalp");
    assert_eq!(access.events.len(), 1, "only the call's save");
}

fn detail(error: &ControlError) -> String {
    error.context.details.as_ref().unwrap()["code"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn save_as_then_set_moves_the_tabs_and_a_repeat_is_no_change() {
    let (mut host, mut access, actor) = parts();
    let value = json!({ "name": "Scalp" });
    let saved =
        on_book::<WorkspaceSaveAsInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(saved["workspace"], "Scalp");
    assert_eq!(saved["changed"], true);
    assert_eq!(host.writes, 1);
    assert_eq!(access.events.len(), 1);
    assert_eq!(host.followed, [1]);
    assert!(
        host.shown.is_empty(),
        "Save As keeps the current pane choices"
    );
    let again =
        on_book::<WorkspaceSaveAsInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(again["changed"], false);
    assert_eq!((host.writes, access.events.len()), (1, 1));
    assert_eq!(host.followed, [1], "a repeat does not rebind drawings");

    let value = json!({ "tab_id": "2", "name": "Scalp" });
    let moved =
        on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(moved["changed"], true);
    assert_eq!(host.shown, [2]);
    let again =
        on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(again["changed"], false);
    assert_eq!(host.shown, [2], "a repeat redraws nothing");
    assert_eq!(host.writes, 1, "tab state lives in the desk");
}

#[test]
fn save_to_answers_the_tabs_it_changed_and_they_are_redrawn() {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let value = json!({ "tab_id": "2", "name": "Scalp" });
    on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    host.shown.clear();

    edit(&mut host, 1);
    let saved = on_book::<SaveTo, _, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(saved["workspace"], "Scalp");
    assert_eq!(saved["tabs_changed"], json!(["2"]));
    assert_eq!(host.shown, [2]);
    let again = on_book::<SaveTo, _, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(again["changed"], false);
    assert_eq!(again["tabs_changed"], json!([]));
}

#[test]
fn a_failed_write_restores_the_book_journals_nothing_and_says_why() {
    for layout_failure in [false, true] {
        let (mut host, mut access, actor) = parts();
        host.write_fails = !layout_failure;
        host.layout_fails = layout_failure;
        let value = json!({ "name": "Scalp" });
        let error = on_book::<WorkspaceSaveAsInput, _, _>(&mut host, &mut access, &actor, &value)
            .unwrap_err();
        assert_eq!(error.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
        assert_eq!(detail(&error), WRITE_FAILED_CODE);
        assert!(error.message.contains(if layout_failure {
            "the disk is full"
        } else {
            "saving is off"
        }));
        assert!(access.events.is_empty());
        assert!(
            host.followed.is_empty(),
            "the prior drawing owner is retained"
        );
        assert!(
            host.book.recipe("Scalp").is_none(),
            "memory matches the file"
        );

        host.write_fails = false;
        host.layout_fails = false;
        let retried =
            on_book::<WorkspaceSaveAsInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
        assert_eq!(retried["changed"], true);
        assert_eq!(host.followed, [1]);
    }
}

#[test]
fn bad_names_are_refused_with_a_stable_code_and_the_reason() {
    let (mut host, mut access, actor) = parts();
    let empty = on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": " " }),
    )
    .unwrap_err();
    assert_eq!(empty.code.as_str(), codes::INVALID_REQUEST);
    assert_eq!(detail(&empty), "workspace.name_empty");
    assert_eq!(empty.message, "a workspace needs a name");
    let taken = on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "default" }),
    )
    .unwrap_err();
    assert_eq!(detail(&taken), "workspace.name_taken");
    let unknown = on_book::<TabWorkspaceSetInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Nope" }),
    )
    .unwrap_err();
    assert_eq!(detail(&unknown), "workspace.unknown");
    let value = json!({ "tab_id": "9", "name": "Default" });
    let stranger =
        on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(stranger.code.as_str(), codes::INVALID_REQUEST);
    assert_eq!(detail(&stranger), "workspace.unknown_tab");
    assert_eq!(stranger.message, "no open tab has id 9");
    let value = json!({ "tab_id": "9" });
    let stranger = on_book::<SaveTo, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(detail(&stranger), "workspace.unknown_tab");
    let gone = on_book::<WorkspaceDeleteInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Nope" }),
    )
    .unwrap_err();
    assert_eq!(gone.code.as_str(), codes::INVALID_REQUEST);
    assert_eq!(detail(&gone), "workspace.unknown");
    assert_eq!(gone.message, "no workspace is called Nope");
    assert_eq!(host.writes, 0);
    assert!(access.events.is_empty());
}

#[test]
fn default_cannot_be_deleted_or_renamed() {
    let (mut host, mut access, actor) = parts();
    let value = json!({ "name": DEFAULT_WORKSPACE });
    let error =
        on_book::<WorkspaceDeleteInput, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(detail(&error), "workspace.default_protected");
    assert_eq!(
        error.message,
        "Default is a built-in template; use Save as to keep changes"
    );
    let value = json!({ "name": DEFAULT_WORKSPACE, "to": "Other" });
    let error =
        on_book::<WorkspaceRenameInput, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(detail(&error), "workspace.default_protected");
}

#[test]
fn delete_moves_tabs_to_default_keeps_edits_and_a_repeat_is_refused() {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let value = json!({ "tab_id": "2", "name": "Scalp" });
    on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    edit(&mut host, 2);
    host.shown.clear();

    let value = json!({ "name": "Scalp" });
    let gone =
        on_book::<WorkspaceDeleteInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(gone["moved"], json!(["1", "2"]));
    assert_eq!(gone["kept_edits"], json!(["2"]));
    assert_eq!(host.shown, [1], "the tab with edits stays as it is");
    let edited = host.book.tab_state(2).unwrap();
    assert_eq!((edited.workspace, edited.modified), ("Default", true));
    let journaled = access.events.len();
    let again =
        on_book::<WorkspaceDeleteInput, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(detail(&again), "workspace.unknown");
    assert_eq!(access.events.len(), journaled, "a refusal journals nothing");
}

#[test]
fn rename_answers_the_cleaned_name() {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let value = json!({ "name": "Scalp", "to": " The  open " });
    let moved =
        on_book::<WorkspaceRenameInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(moved["workspace"], "The open");
    assert_eq!(moved["changed"], true);
    let value = json!({ "name": "The open", "to": "The open" });
    let same =
        on_book::<WorkspaceRenameInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(same["changed"], false);
}

#[test]
fn revert_drops_the_edit_unsaved_and_its_undo_brings_it_back_once() {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let saved = host.book.tab_copy(1).cloned();
    let journaled = access.events.len();
    let clean = on_book::<Revert, _, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(clean["changed"], false, "nothing to revert");
    assert_eq!(access.events.len(), journaled, "no change, no row");

    edit(&mut host, 1);
    let edited = host.book.tab_copy(1).cloned();
    let written = host.writes;
    let reverted = on_book::<Revert, _, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(
        reverted,
        json!({ "tab_id": "1", "workspace": "Scalp", "changed": true })
    );
    assert_eq!(host.book.tab_copy(1).cloned(), saved);
    assert_eq!(host.writes, written, "a revert writes nothing");
    assert_eq!(host.told, [1], "it wins over what other tabs show");
    let kinds = |access: &FakeAccess| {
        (access.events.iter().skip(journaled))
            .map(|event| event.kind.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(&access), ["workspace.reverted"]);

    let back =
        on_book::<RevertUndo, _, _>(&mut host, &mut access, &actor, &json!({ "tab_id": "1" }))
            .unwrap();
    assert_eq!(back["changed"], true);
    assert_eq!(host.book.tab_copy(1).cloned(), edited);
    let again = on_book::<RevertUndo, _, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(again["changed"], false, "taken once");
    assert_eq!(
        kinds(&access),
        ["workspace.reverted", "workspace.revert_undone"]
    );

    let unknown = json!({ "tab_id": "99" });
    let refused = on_book::<Revert, _, _>(&mut host, &mut access, &actor, &unknown).unwrap_err();
    assert_eq!(detail(&refused), "workspace.unknown_tab");
}

#[test]
fn list_names_every_workspace_with_its_summary_and_tabs() {
    let (mut host, mut access, actor) = parts();
    edit(&mut host, 1);
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let rows =
        on_book::<WorkspaceListInput, _, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(
        rows["workspaces"],
        json!([
            { "name": "Default", "summary": "as the feed opens", "tabs": ["2"],
              "colour": SLATE.clone() },
            { "name": "Scalp", "summary": "Flow · 0 ind", "tabs": ["1"],
              "colour": COBALT.clone() },
        ])
    );
}

#[test]
fn every_journal_row_reads_a_field_the_event_carries() {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let value = json!({ "tab_id": "2", "name": "Scalp" });
    on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    edit(&mut host, 1);
    on_book::<SaveTo, _, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    edit(&mut host, 2);
    let value = json!({ "tab_id": "2", "save": false });
    on_book::<TabCloseInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    on_book::<WorkspaceAutosaveInput, _, _>(&mut host, &mut access, &actor, &json!({ "on": true }))
        .unwrap();
    let value = json!({ "name": "Scalp", "to": "Open" });
    on_book::<WorkspaceRenameInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    on_book::<WorkspaceDeleteInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Open" }),
    )
    .unwrap();
    edit(&mut host, 1);
    on_book::<WorkspaceNewInput, _, _>(&mut host, &mut access, &actor, &json!({ "name": "Blank" }))
        .unwrap();
    let value = json!({ "name": "Blank", "colour": "#3A7BD5" });
    on_book::<WorkspaceColourSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    edit(&mut host, 1);
    on_book::<Revert, _, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    on_book::<RevertUndo, _, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    for row in READBACKS {
        let kind = row.event.unwrap();
        let field = row.field.strip_prefix("payload.").unwrap();
        assert!(
            access
                .events
                .iter()
                .filter(|event| event.kind.as_str() == kind)
                .all(|event| event.payload.get(field).is_some()),
            "{kind}"
        );
        assert!(
            access
                .events
                .iter()
                .any(|event| event.kind.as_str() == kind),
            "{kind} was never journaled"
        );
    }
}

/// Slate, Cobalt and Sky as the wire spells a preset.
static SLATE: std::sync::LazyLock<Value> = std::sync::LazyLock::new(
    || json!({ "preset": "slate", "index": 4, "light": "#56606E", "dark": "#A3ADBA" }),
);
static COBALT: std::sync::LazyLock<Value> = std::sync::LazyLock::new(
    || json!({ "preset": "cobalt", "index": 0, "light": "#2F5BD8", "dark": "#7393F5" }),
);
static SKY: std::sync::LazyLock<Value> = std::sync::LazyLock::new(
    || json!({ "preset": "sky", "index": 2, "light": "#1F86BF", "dark": "#5DBDEB" }),
);

/// A free colour is taken at once; a held one is refused without `swap`,
/// naming its owner and what the owner would get, and swapped with it; a
/// repeat writes nothing; an unknown name and a bad colour are refused.
#[test]
fn colour_set_takes_a_free_colour_and_swaps_a_held_one_only_when_asked() {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Other", "colour": "#010203" }),
    )
    .unwrap();
    let (writes, journaled) = (host.writes, access.events.len());
    let free = json!({ "name": "Scalp", "colour": "sky" });
    let taken =
        on_book::<WorkspaceColourSetInput, _, _>(&mut host, &mut access, &actor, &free).unwrap();
    assert_eq!(
        taken,
        json!({ "workspace": "Scalp", "colour": SKY.clone(), "changed": true,
                "swapped_with": null, "holder_colour": null, "warnings": [] })
    );
    assert_eq!(
        (host.writes, access.events.len()),
        (writes + 1, journaled + 1)
    );

    let held = json!({ "name": "Scalp", "colour": "#010203" });
    let refused = on_book::<WorkspaceColourSetInput, _, _>(&mut host, &mut access, &actor, &held)
        .unwrap_err();
    assert_eq!(detail(&refused), "workspace.colour_taken");
    let details = refused.context.details.as_ref().unwrap();
    assert_eq!(details["owners"], json!(["Other"]));
    assert_eq!(details["owner_would_get"], SKY.clone());
    assert!(refused.message.contains("Other"), "{}", refused.message);
    assert_eq!(
        (host.writes, access.events.len()),
        (writes + 1, journaled + 1)
    );

    let swap = json!({ "name": "Scalp", "colour": "#010203", "swap": true });
    let swapped =
        on_book::<WorkspaceColourSetInput, _, _>(&mut host, &mut access, &actor, &swap).unwrap();
    assert_eq!(
        swapped,
        json!({ "workspace": "Scalp", "colour": json!({"custom":"#010203","light":"#010203","dark":"#010203"}), "changed": true,
                "swapped_with": "Other", "holder_colour": SKY.clone(),
                "warnings": [{"kind":"low_contrast","theme":"dark"}] })
    );
    let event = access.events.last().unwrap();
    assert_eq!(event.payload["colour"], "#010203");
    assert_eq!(event.payload["swapped_with"], "Other");
    assert_eq!(event.payload["holder_colour"], "sky");
    assert_eq!(
        (host.writes, access.events.len()),
        (writes + 2, journaled + 2)
    );

    let again =
        on_book::<WorkspaceColourSetInput, _, _>(&mut host, &mut access, &actor, &swap).unwrap();
    assert_eq!(again["changed"], false);
    assert_eq!(
        (host.writes, access.events.len()),
        (writes + 2, journaled + 2)
    );

    let value = json!({ "name": "Nope", "colour": "sky" });
    let refused = on_book::<WorkspaceColourSetInput, _, _>(&mut host, &mut access, &actor, &value)
        .unwrap_err();
    assert_eq!(detail(&refused), "workspace.unknown");
    for bad in ["green", "#12345", "Custom", ""] {
        let value = json!({ "name": "Scalp", "colour": bad });
        let refused =
            on_book::<WorkspaceColourSetInput, _, _>(&mut host, &mut access, &actor, &value)
                .unwrap_err();
        assert_eq!(detail(&refused), "workspace.colour_invalid", "{bad}");
    }
    assert_eq!(host.writes, writes + 2);
}

/// A custom colour reads the same on `workspace.list`, on the snapshot's
/// rows and on the tab using it.
#[test]
fn a_custom_colour_reads_alike_on_the_list_the_rows_and_the_tab() {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let value = json!({ "name": "Scalp", "colour": "#3a7bd5" });
    on_book::<WorkspaceColourSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    let wire = json!({ "custom": "#3A7BD5", "light": "#3A7BD5", "dark": "#3A7BD5" });
    let rows =
        on_book::<WorkspaceListInput, _, _>(&mut host, &mut access, &actor, &json!({})).unwrap();
    assert_eq!(rows["workspaces"][1]["colour"], wire);
    let book = host.workspace_book_ref().unwrap();
    assert_eq!(
        json!(book.tab_colour(1).map(WorkspaceColourDto::from)),
        wire
    );
    let snapshot = colour_rows(book);
    assert_eq!(json!(snapshot[1].colour), wire);
    assert_eq!(json!(snapshot[0].colour), SLATE.clone());
}

/// A tab the book has not adopted reads `Default`'s colour in the snapshot,
/// as the strip and the capsule paint it.
#[test]
fn a_tab_not_yet_adopted_reads_defaults_colour() {
    let (host, _, _) = parts();
    let book = host.workspace_book_ref().unwrap();
    assert!(book.tab_state(99).is_none(), "tab 99 is not adopted");
    assert_eq!(book.tab_workspace(99), DEFAULT_WORKSPACE);
    let colour = book.tab_colour(99).map(WorkspaceColourDto::from);
    assert_eq!(json!(colour), SLATE.clone());
}

/// A failed write leaves both colours where they were.
#[test]
fn a_colour_that_cannot_be_written_changes_nothing() {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    host.write_fails = true;
    let before = host.book.clone();
    let value = json!({ "name": "Scalp", "colour": "sky", "swap": true });
    let refused = on_book::<WorkspaceColourSetInput, _, _>(&mut host, &mut access, &actor, &value)
        .unwrap_err();
    assert_eq!(detail(&refused), WRITE_FAILED_CODE);
    assert_eq!(host.book, before);
}

/// New workspace asks the name first: the row opens the dialog and nothing
/// else, and Esc closes it with the book, the disk, the charts and the journal
/// as they were.
#[test]
fn new_workspace_esc_leaves_the_chart_untouched() {
    let (mut host, mut access, actor) = parts();
    edit(&mut host, 1);
    let before = host.book.clone();
    let mut menu = WorkspaceMenuState::default();
    let note = apply_row_command(
        &mut host,
        Some((&mut access, &actor)),
        &mut menu,
        1,
        "WINV26",
        WorkspaceCommand::BeginNew,
    );
    assert_eq!(note, None);
    assert_eq!(menu.dialog.as_ref().unwrap().mode, NameDialogMode::New);
    menu.dialog.as_mut().unwrap().name = "Blank".to_owned();
    menu.close_dialog();
    assert_eq!(host.book, before, "the tab keeps its edits");
    assert!(host.shown.is_empty(), "no chart was redrawn");
    assert_eq!((host.writes, access.events.len()), (0, 0));
}

/// Enter makes the empty recipe, moves only that tab and says so; a refused
/// name keeps the dialog and changes nothing.
#[test]
fn new_workspace_applies_on_enter_and_a_taken_name_stays_in_the_dialog() {
    let (mut host, mut access, actor) = parts();
    edit(&mut host, 1);
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let mut menu = WorkspaceMenuState::default();
    let mut submit = |host: &mut FakeHost, menu: &mut WorkspaceMenuState, name: &str| {
        apply_row_command(
            host,
            Some((&mut access, &actor)),
            menu,
            1,
            "WINV26",
            WorkspaceCommand::BeginNew,
        );
        menu.dialog.as_mut().unwrap().name = name.to_owned();
        apply_row_command(
            host,
            Some((&mut access, &actor)),
            menu,
            1,
            "WINV26",
            WorkspaceCommand::SubmitDialog,
        )
    };
    let before = host.book.clone();
    assert_eq!(submit(&mut host, &mut menu, "scalp"), None);
    assert!(menu.dialog.as_ref().unwrap().refusal.is_some());
    assert_eq!(host.book, before);
    menu.close_dialog();
    let note = submit(&mut host, &mut menu, "Blank");
    assert_eq!(note, Some(text::created_toast("WINV26", "Blank")));
    assert!(menu.dialog.is_none());
    assert_eq!(
        host.book
            .tab_state(1)
            .map(|state| (state.workspace, state.modified)),
        Some(("Blank", false))
    );
    assert_eq!(host.book.tab_state(2).unwrap().workspace, DEFAULT_WORKSPACE);
    assert_eq!(host.shown, [1]);
}

/// `workspace.new` is not `workspace.save_as`: it copies no indicators, and a
/// repeat is refused with the name taken.
#[test]
fn the_new_call_makes_an_empty_recipe_and_a_repeat_is_refused() {
    let (mut host, mut access, actor) = parts();
    edit(&mut host, 1);
    let made = on_book::<WorkspaceNewInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Blank" }),
    )
    .unwrap();
    assert_eq!(
        made,
        json!({ "tab_id": "1", "workspace": "Blank", "dropped_edits": false })
    );
    assert!(
        host.book.recipe("Blank").unwrap().panes[0]
            .indicators
            .is_empty()
    );
    assert_eq!(host.writes, 1);
    let again = on_book::<WorkspaceNewInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Blank" }),
    )
    .unwrap_err();
    assert_eq!(detail(&again), "workspace.name_taken");
    assert_eq!((host.writes, access.events.len()), (1, 1));
}

/// Creation choices describe the complete starter even before the original
/// tab has supplied a canvas. Invalid counts or intervals leave nothing behind.
#[test]
fn new_validates_the_initial_canvas_before_writing_or_redrawing() {
    let (mut host, mut access, actor) = parts();
    let before = host.book.clone();
    for options in [
        json!({"name":"Blank","charts":0}),
        json!({"name":"Blank","charts":9}),
        json!({"name":"Blank","timeframe_ms":"0"}),
    ] {
        assert!(
            on_book::<WorkspaceNewInput, _, _>(&mut host, &mut access, &actor, &options).is_err()
        );
        assert_eq!(host.book, before);
        assert_eq!(
            (host.writes, access.events.len(), host.shown.len()),
            (0, 0, 0)
        );
    }
    let options = json!({"charts":8,"timeframe_ms":"120000"});
    let made =
        on_book::<WorkspaceNewInput, _, _>(&mut host, &mut access, &actor, &options).unwrap();
    assert_eq!(made["workspace"], "Workspace 2");
    let recipe = host.book.recipe("Workspace 2").unwrap();
    assert_eq!(recipe.context_panes().len(), 8);
    assert!(
        recipe
            .context_panes()
            .iter()
            .all(|pane| pane.bars.as_deref() == Some("time:120000"))
    );
}

/// Turning autosave on writes every held edit at once and the desk once; a
/// repeat changes nothing.
#[test]
fn autosave_on_saves_the_pending_edits_and_a_repeat_is_no_change() {
    let (mut host, mut access, actor) = parts();
    share_editable_workspace(&mut host);
    edit(&mut host, 1);
    assert!(host.book.tab_state(1).unwrap().modified);
    let on = on_book::<WorkspaceAutosaveInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "on": true }),
    )
    .unwrap();
    assert_eq!(on["auto_save"], true);
    assert_eq!(on["changed"], true);
    assert_eq!(on["saved"][0]["workspace"], "Shared");
    assert_eq!(host.desk_writes, [true]);
    assert!(!host.book.differs(1), "the edit reached its workspace");
    assert!(!host.book.tab_state(1).unwrap().modified);
    let again = on_book::<WorkspaceAutosaveInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "on": true }),
    )
    .unwrap();
    assert_eq!(
        (again["changed"].clone(), host.desk_writes.len()),
        (json!(false), 1)
    );
}

/// A desk write that fails takes the choice back and saves nothing.
#[test]
fn a_failed_desk_write_keeps_autosave_as_it_was() {
    let (mut host, mut access, actor) = parts();
    edit(&mut host, 1);
    host.write_fails = true;
    on_book::<WorkspaceAutosaveInput, _, _>(&mut host, &mut access, &actor, &json!({ "on": true }))
        .unwrap_err();
    assert!(!host.book.autosave());
    assert!(host.book.tab_state(1).unwrap().modified);
    assert!(access.events.is_empty());
}

/// With autosave on an edit never marks, and the write-through saves it.
#[test]
fn autosave_on_writes_through_and_never_marks() {
    let (mut host, mut access, actor) = autosaving();
    share_editable_workspace(&mut host);
    edit(&mut host, 1);
    assert!(!host.book.tab_state(1).unwrap().modified);
    assert!(host.book.unsaved_edits(1).is_none());
    let notes = write_through(&mut host, Some((&mut access, &actor)), &[1]);
    assert_eq!(notes, ["Shared saved \u{b7} SYM2 follows"], "tab 2 follows");
    assert!(!host.book.differs(1));
    assert_eq!(host.writes, 1);
    let value = json!({ "tab_id": "2", "name": "Shared" });
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Solo" }),
    )
    .unwrap();
    on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    edit(&mut host, 1);
    let notes = write_through(&mut host, Some((&mut access, &actor)), &[1]);
    assert!(notes.is_empty(), "no toast without followers: {notes:?}");
}

/// `tab.close` with edits held and no flag refuses and keeps the tab; `save`
/// true writes then closes, false closes and the workspace keeps its recipe.
#[test]
fn tab_close_refuses_unsaved_edits_then_obeys_the_flag() {
    let (mut host, mut access, actor) = parts();
    share_editable_workspace(&mut host);
    edit(&mut host, 1);
    let value = json!({ "tab_id": "1" });
    let refused =
        on_book::<TabCloseInput, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(detail(&refused), "workspace.unsaved_edits");
    let details = refused.context.details.clone().unwrap();
    assert_eq!(details["workspace"], "Shared");
    assert_eq!(details["followers"], json!(["SYM2"]));
    assert_eq!(host.tabs, [1, 2], "the tab stays open");
    assert!(access.events.is_empty());

    let value = json!({ "tab_id": "1", "save": true });
    let closed = on_book::<TabCloseInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(closed["tab_id"], "1");
    assert_eq!(closed["saved"]["workspace"], "Shared");
    assert_eq!(host.closed, [1]);
    assert_eq!(host.writes, 1);
}

#[test]
fn tab_close_without_saving_leaves_the_workspace_as_it_was() {
    let (mut host, mut access, actor) = parts();
    edit(&mut host, 1);
    let before = host.book.recipe(DEFAULT_WORKSPACE).cloned();
    let value = json!({ "tab_id": "1", "save": false });
    let closed = on_book::<TabCloseInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(closed["saved"], Value::Null);
    assert_eq!(host.closed, [1]);
    assert_eq!(host.writes, 0);
    assert_eq!(host.book.recipe(DEFAULT_WORKSPACE).cloned(), before);
}

/// Autosave on: a close never asks; the pending edit is written first.
#[test]
fn tab_close_with_autosave_on_never_asks() {
    let (mut host, mut access, actor) = autosaving();
    share_editable_workspace(&mut host);
    edit(&mut host, 1);
    let closed =
        on_book::<TabCloseInput, _, _>(&mut host, &mut access, &actor, &json!({ "tab_id": "1" }))
            .unwrap();
    assert_eq!(closed["tab_id"], "1");
    assert_eq!((host.closed.as_slice(), host.writes), ([1].as_slice(), 1));
}

const DRAWN: &str = "version = 1\n\n[[drawings]]\nvenue = \"mt5\"\nasset = \"WINZ26\"\nrole = \"flow\"\n\n[[drawings.items]]\ntool = \"horizontal-line\"\nband = { axis = \"price\" }\ncolor = [255, 200, 0, 255]\nwidth_px = 1.5\nfill_alpha = 0\npoints = [{ time_ms = 1000, price = 67000.5, bar = 3.0 }]\n";

fn flow_key() -> DrawingKey {
    DrawingKey::of_pane("mt5", "WINZ26".to_owned(), None)
}

/// One saved level erased while drawing autosave is suspended.
fn with_paused_drawing(host: &mut FakeHost) {
    let saved = market_settings::parse_settings(DRAWN).unwrap();
    let mut market = MarketSettingsStore::new(saved, "market-settings.toml".into(), false);
    let now = std::time::Instant::now();
    market.set_drawing_autosave(&flow_key(), false, now);
    market
        .settings_mut()
        .restore(&MarketSettings::default(), &flow_key());
    market.mark_changed(now);
    host.market = Some(market);
}

fn assert_paused_snapshot(host: &FakeHost) {
    let market = host.market.as_ref().unwrap();
    assert!(!market.drawing_autosave(&flow_key()));
    assert!(market.settings().drawings(&flow_key()).is_empty());
    assert_eq!(market.persistence_document().drawings(&flow_key()).len(), 1);
}

#[test]
fn workspace_save_commits_configuration_and_preserves_paused_drawings() {
    let (mut host, mut access, actor) = parts();
    share_editable_workspace(&mut host);
    with_paused_drawing(&mut host);
    assert!(!host.book.tab_state(1).unwrap().modified);
    edit(&mut host, 1);
    let saved =
        on_book::<SaveTo, _, _>(&mut host, &mut access, &actor, &json!({ "tab_id": "1" })).unwrap();
    assert_eq!(saved["changed"], true);
    assert_eq!(host.layout_writes, 1);
    assert!(!host.book.tab_state(1).unwrap().modified);
    assert_paused_snapshot(&host);
}

#[test]
fn workspace_close_without_saving_leaves_drawings_and_preference_alone() {
    let (mut host, mut access, actor) = parts();
    with_paused_drawing(&mut host);
    on_book::<TabCloseInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "tab_id": "1", "save": false }),
    )
    .unwrap();
    assert_paused_snapshot(&host);
    assert_eq!(host.layout_writes, 0);
}

#[test]
fn workspace_autosave_never_switches_drawing_autosave() {
    let (mut host, mut access, actor) = parts();
    with_paused_drawing(&mut host);
    for on in [true, false] {
        on_book::<WorkspaceAutosaveInput, _, _>(
            &mut host,
            &mut access,
            &actor,
            &json!({ "on": on }),
        )
        .unwrap();
        assert_paused_snapshot(&host);
    }
    assert_eq!(
        host.layout_writes, 1,
        "on saves layout configuration without a recipe edit"
    );
}

fn row(
    host: &mut FakeHost,
    access: &mut FakeAccess,
    actor: &ActorContext,
    menu: &mut WorkspaceMenuState,
    command: WorkspaceCommand,
) -> Option<String> {
    apply_row_command(host, Some((access, actor)), menu, 1, "SYM1", command)
}

/// Saving at a protected tab's close or exit prompt starts Save as and
/// keeps the tab and its changes while the trader chooses a name.
#[test]
fn an_edited_default_offers_save_as_on_close_and_exit() {
    for scope in [CloseScope::Tabs, CloseScope::App] {
        let (mut host, mut access, actor) = parts();
        edit(&mut host, 1);
        let before = host.book.clone();
        let mut menu = WorkspaceMenuState::default();
        let close = WorkspaceCommand::Close(scope, vec![1]);
        row(&mut host, &mut access, &actor, &mut menu, close);
        assert_eq!(
            close_prompt(&menu.close).unwrap().buttons[2],
            text::SAVE_AS_DIALOG_TITLE
        );
        answer(&mut host, &mut access, &actor, &mut menu, CloseAnswer::Save);
        assert!(menu.close.scope().is_none());
        assert!(!menu.close.take_exit());
        assert_eq!(host.tabs, [1, 2]);
        assert_eq!(host.book, before);
        assert_eq!(menu.dialog.as_ref().unwrap().tab, 1);
        row(
            &mut host,
            &mut access,
            &actor,
            &mut menu,
            WorkspaceCommand::SubmitDialog,
        );
        assert_ne!(host.book.tab_workspace(1), DEFAULT_WORKSPACE);
        assert_eq!(
            host.book.recipe(DEFAULT_WORKSPACE),
            before.recipe(DEFAULT_WORKSPACE)
        );
        assert_eq!(host.book.tab_copy(1), before.tab_copy(1));
    }
}

/// The window's prompt and `tab.close` ask one question: same words, and the
/// prompt's Save writes then closes.
#[test]
fn the_close_prompt_asks_what_tab_close_refuses_with() {
    let (mut host, mut access, actor) = parts();
    share_editable_workspace(&mut host);
    edit(&mut host, 1);
    let refused =
        on_book::<TabCloseInput, _, _>(&mut host, &mut access, &actor, &json!({ "tab_id": "1" }))
            .unwrap_err();
    let mut menu = WorkspaceMenuState::default();
    let close_one = WorkspaceCommand::Close(CloseScope::Tabs, vec![1]);
    assert_eq!(
        row(&mut host, &mut access, &actor, &mut menu, close_one),
        None
    );
    let prompt = close_prompt(&menu.close).expect("the close asks");
    assert_eq!(prompt.title, "Close SYM1");
    let body = String::from(
        "This tab changed its layout since Shared was last saved. \
         Saving changes footprint style. Saving also changes SYM2.",
    );
    assert_eq!(prompt.body, body);
    assert!(refused.message.starts_with(&body), "{}", refused.message);
    let save = "Save to Shared".to_owned();
    assert_eq!(
        prompt.buttons,
        ["Cancel", "Close without saving", save.as_str()]
    );
    assert_eq!((prompt.enter, prompt.escape), (Some(2), 0));
    assert_eq!(host.tabs, [1, 2], "nothing closes before the answer");

    let answer = WorkspaceCommand::AnswerClose(CloseAnswer::Save);
    assert_eq!(row(&mut host, &mut access, &actor, &mut menu, answer), None);
    assert_eq!((host.closed.as_slice(), host.writes), ([1].as_slice(), 1));
    assert!(close_prompt(&menu.close).is_none());
}

#[test]
fn cancel_on_the_close_prompt_closes_and_writes_nothing() {
    let (mut host, mut access, actor) = parts();
    edit(&mut host, 1);
    let mut menu = WorkspaceMenuState::default();
    let close_one = WorkspaceCommand::Close(CloseScope::Tabs, vec![1]);
    row(&mut host, &mut access, &actor, &mut menu, close_one);
    let answer = WorkspaceCommand::AnswerClose(CloseAnswer::Cancel);
    row(&mut host, &mut access, &actor, &mut menu, answer);
    assert!(host.closed.is_empty());
    assert_eq!(host.writes, 0);
    assert!(close_prompt(&menu.close).is_none());
    assert!(
        host.book.tab_state(1).unwrap().modified,
        "the edits stay held"
    );
}

/// An exit asks per tab holding edits, in order, and closes no tab: the desk
/// reopens them all. Once every tab is settled the window may go.
#[test]
fn an_exit_asks_per_pending_tab_and_keeps_every_tab() {
    let (mut host, mut access, actor) = parts();
    share_editable_workspace(&mut host);
    edit(&mut host, 1);
    edit(&mut host, 2);
    let mut menu = WorkspaceMenuState::default();
    let exit = WorkspaceCommand::Close(CloseScope::App, vec![1, 2]);
    row(&mut host, &mut access, &actor, &mut menu, exit);
    assert_eq!(close_prompt(&menu.close).unwrap().title, "Close SYM1");
    let discard = WorkspaceCommand::AnswerClose(CloseAnswer::CloseWithoutSaving);
    row(&mut host, &mut access, &actor, &mut menu, discard);
    assert!(!menu.close.take_exit(), "the second tab still asks");
    assert_eq!(close_prompt(&menu.close).unwrap().title, "Close SYM2");
    let save = WorkspaceCommand::AnswerClose(CloseAnswer::Save);
    row(&mut host, &mut access, &actor, &mut menu, save);
    assert!(menu.close.take_exit());
    assert_eq!(host.writes, 1, "only the saved tab wrote");
    assert!(host.closed.is_empty(), "an exit closes no tab");
}

/// The script panel's edits are asked about after the tabs, workspace autosave
/// on or off; a refused save shows its reason and keeps the tabs unsettled.
#[test]
fn an_exit_asks_about_the_script_panel_s_edits() {
    for autosaves in [false, true] {
        let (mut host, mut access, actor) = if autosaves { autosaving() } else { parts() };
        host.unsaved_script = Some("line.js".into());
        let mut menu = WorkspaceMenuState::default();
        let tab = WorkspaceCommand::Close(CloseScope::Tabs, vec![2]);
        row(&mut host, &mut access, &actor, &mut menu, tab);
        assert!(close_prompt(&menu.close).is_none(), "a tab leaves it open");
        let exit = WorkspaceCommand::Close(CloseScope::App, vec![1, 2]);
        row(&mut host, &mut access, &actor, &mut menu, exit);
        let prompt = close_prompt(&menu.close).unwrap();
        assert_eq!(
            (prompt.title.as_str(), prompt.note),
            ("Close quantick", None)
        );
        // True of an indicator, checked first, and of a strategy, which is not.
        let body = "line.js has edits that are not saved. \
                    If saving them fails, quantick stays open and says why.";
        assert_eq!(prompt.body, body);
        assert!(menu.asking(), "the window's keys stand down for it");
        let answers = ["Cancel", "Close without saving", "Save and close"];
        assert_eq!(prompt.buttons, answers);
        assert_eq!((prompt.enter, prompt.escape), (Some(2), 0));

        let save = || WorkspaceCommand::AnswerClose(CloseAnswer::Save);
        row(&mut host, &mut access, &actor, &mut menu, save());
        assert!(menu.close.owes_script_save() && close_prompt(&menu.close).is_none());
        let refused = WorkspaceCommand::ScriptSaved(Some("line 2 throws".into()));
        row(&mut host, &mut access, &actor, &mut menu, refused);
        assert!(!menu.close.take_exit(), "the app stays open");
        let note = close_prompt(&menu.close).unwrap().note;
        assert_eq!(note.as_deref(), Some("Not saved: line 2 throws"));

        row(&mut host, &mut access, &actor, &mut menu, save());
        let saved = WorkspaceCommand::ScriptSaved(None);
        row(&mut host, &mut access, &actor, &mut menu, saved);
        assert!(menu.close.take_exit());
    }
}

/// Script edits made while a tab's question is up are asked about in turn, and
/// ones saved by then are not.
#[test]
fn an_exit_looks_at_the_script_once_the_tabs_are_answered() {
    for (at_first, by_then) in [(None, Some("line.js")), (Some("line.js"), None)] {
        let (mut host, mut access, actor) = parts();
        edit(&mut host, 1);
        host.unsaved_script = at_first.map(str::to_owned);
        let mut menu = WorkspaceMenuState::default();
        let exit = WorkspaceCommand::Close(CloseScope::App, vec![1, 2]);
        row(&mut host, &mut access, &actor, &mut menu, exit);
        assert_eq!(close_prompt(&menu.close).unwrap().title, "Close SYM1");
        host.unsaved_script = by_then.map(str::to_owned);
        let discard = || WorkspaceCommand::AnswerClose(CloseAnswer::CloseWithoutSaving);
        row(&mut host, &mut access, &actor, &mut menu, discard());
        let asked = menu.close.script_question().map(|asked| &*asked.name);
        assert_eq!(asked, by_then);
        assert_eq!(menu.close.take_exit(), by_then.is_none());
        if by_then.is_some() {
            row(&mut host, &mut access, &actor, &mut menu, discard());
            assert!(menu.close.take_exit(), "asked once");
        }
    }
}

/// Autosave on: an exit asks nothing and writes the pending edit first.
#[test]
fn an_exit_with_autosave_on_flushes_and_never_asks() {
    let (mut host, mut access, actor) = autosaving();
    share_editable_workspace(&mut host);
    edit(&mut host, 1);
    let mut menu = WorkspaceMenuState::default();
    let exit = WorkspaceCommand::Close(CloseScope::App, vec![1, 2]);
    assert_eq!(row(&mut host, &mut access, &actor, &mut menu, exit), None);
    assert!(close_prompt(&menu.close).is_none());
    assert!(menu.close.take_exit());
    assert_eq!(host.writes, 1, "the pending edit reached the disk");
}

/// The window's last tab stays, and the prompt path says nothing about it.
#[test]
fn closing_the_last_tab_from_the_strip_is_quiet() {
    let (mut host, mut access, actor) = autosaving();
    host.tabs = vec![1];
    let mut menu = WorkspaceMenuState::default();
    let close_one = WorkspaceCommand::Close(CloseScope::Tabs, vec![1]);
    assert_eq!(
        row(&mut host, &mut access, &actor, &mut menu, close_one),
        None
    );
    assert!(host.closed.is_empty());
    assert!(
        menu.close.request(CloseScope::Tabs, [1]),
        "nothing is left in flight"
    );
}

#[test]
fn a_save_whose_layout_write_fails_restores_the_recipe_and_retries() {
    let (mut host, mut access, actor) = parts();
    share_editable_workspace(&mut host);
    with_paused_drawing(&mut host);
    edit(&mut host, 1);
    let before = host.book.recipe("Shared").cloned();
    host.layout_fails = true;
    let value = json!({ "tab_id": "1" });
    let error = on_book::<SaveTo, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(detail(&error), WRITE_FAILED_CODE);
    assert!(error.message.contains("the disk is full"));
    assert_eq!(access.events.len(), 0);
    assert_eq!(host.writes, 2, "the recipe and its rollback");
    assert_eq!(
        host.persisted.as_ref().unwrap().recipe("Shared").cloned(),
        before
    );
    assert_eq!(host.book.recipe("Shared").cloned(), before);
    assert!(host.book.tab_state(1).unwrap().modified);
    assert_paused_snapshot(&host);
    host.layout_fails = false;
    on_book::<SaveTo, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert!(!host.book.tab_state(1).unwrap().modified);
}

fn answer(
    host: &mut FakeHost,
    access: &mut FakeAccess,
    actor: &ActorContext,
    menu: &mut WorkspaceMenuState,
    answer: CloseAnswer,
) {
    row(
        host,
        access,
        actor,
        menu,
        WorkspaceCommand::AnswerClose(answer),
    );
}

/// An exit answers tab 1 Close without saving, then tab 2 Cancel: the app
/// stays open with tab 1 exactly as it was, on screen and in the stores.
#[test]
fn an_exit_cancelled_on_a_later_tab_lets_nothing_go() {
    let (mut host, mut access, actor) = parts();
    with_paused_drawing(&mut host);
    edit(&mut host, 1);
    edit(&mut host, 2);
    let before = host.book.clone();
    let mut menu = WorkspaceMenuState::default();
    let exit = WorkspaceCommand::Close(CloseScope::App, vec![1, 2]);
    row(&mut host, &mut access, &actor, &mut menu, exit);
    answer(
        &mut host,
        &mut access,
        &actor,
        &mut menu,
        CloseAnswer::CloseWithoutSaving,
    );
    assert_eq!(close_prompt(&menu.close).unwrap().title, "Close SYM2");
    answer(
        &mut host,
        &mut access,
        &actor,
        &mut menu,
        CloseAnswer::Cancel,
    );
    assert!(!menu.close.take_exit());
    assert_eq!(host.book, before, "tab 1 keeps its edits and its count");
    assert!(
        host.market.as_ref().unwrap().owes_write(),
        "the paused preference still needs persistence"
    );
    assert!(host.shown.is_empty(), "nothing was redrawn");
    assert_eq!((host.writes, access.events.len()), (0, 0));
}

/// An exit's Close without saving lets the recipe copy go too: the desk keeps
/// no edits for that tab, so the next launch opens it on its workspace.
#[test]
fn an_exit_without_saving_leaves_the_desk_no_edits_to_restore() {
    let (mut host, mut access, actor) = parts();
    share_editable_workspace(&mut host);
    edit(&mut host, 1);
    edit_to(&mut host, 2, "volume");
    let mut menu = WorkspaceMenuState::default();
    let exit = WorkspaceCommand::Close(CloseScope::App, vec![1, 2]);
    row(&mut host, &mut access, &actor, &mut menu, exit);
    answer(
        &mut host,
        &mut access,
        &actor,
        &mut menu,
        CloseAnswer::CloseWithoutSaving,
    );
    answer(&mut host, &mut access, &actor, &mut menu, CloseAnswer::Save);
    assert!(menu.close.take_exit());
    let (workspace, copy) = host.book.saved_fields(1);
    assert_eq!((workspace.as_deref(), copy), (Some("Shared"), None));
    let mut next = host.book.clone();
    next.close_tab(1);
    next.restore_tab(1, "Shared", None);
    assert_eq!(next.tab_copy(1), host.book.recipe("Shared"));
    assert_eq!(host.book.tab_copy(1), host.book.recipe("Shared"));
    assert_eq!(host.shown, [1], "the screen shows what is kept");
    assert_eq!(host.told, [1], "whatever tab 2 still shows");
    assert_eq!(host.writes, 1, "tab 2's save");
}

/// The window's last tab refuses before anything is written: no flush, no
/// save, whatever the flag says.
#[test]
fn closing_the_last_tab_refuses_before_it_writes() {
    for save in [None, Some(true)] {
        let (mut host, mut access, actor) = autosaving();
        host.tabs = vec![1];
        edit(&mut host, 1);
        let value = json!({ "tab_id": "1", "save": save });
        let error =
            on_book::<TabCloseInput, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
        assert_eq!(detail(&error), LAST_TAB_CODE);
        assert_eq!((host.writes, access.events.len()), (0, 0), "{save:?}");
        assert!(host.book.differs(1));
    }
}

/// A tab the broker holds something on refuses before anything is written,
/// by the call and by the window's close, which asks nothing first.
#[test]
fn closing_a_tab_the_broker_holds_refuses_before_it_writes() {
    let (mut host, mut access, actor) = autosaving();
    host.held = Some(1);
    edit(&mut host, 1);
    let value = json!({ "tab_id": "1", "save": true });
    let error = on_book::<TabCloseInput, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(detail(&error), BROKER_HOLDS_CODE);
    let mut menu = WorkspaceMenuState::default();
    let close = WorkspaceCommand::Close(CloseScope::Tabs, vec![1]);
    let said = row(&mut host, &mut access, &actor, &mut menu, close);
    assert_eq!(said.as_deref(), Some("SYM1 is held"));
    assert_eq!((host.writes, access.events.len()), (0, 0));
    assert_eq!(host.tabs, [1, 2]);
}

/// Autosave on, a write-through that fails: the tab reads modified, the
/// failure toasts once however often the frame retries, and a retry that
/// lands clears the mark.
#[test]
fn a_failed_write_through_marks_the_tab_and_toasts_once() {
    let (mut host, mut access, actor) = autosaving();
    share_editable_workspace(&mut host);
    edit(&mut host, 1);
    host.write_fails = true;
    let notes = write_through(&mut host, Some((&mut access, &actor)), &[1]);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        host.book.tab_state(1).unwrap().modified,
        "not saved, so marked"
    );
    assert_eq!(host.book.failed_writes(), [1], "the frame retries it");
    let again = write_through(&mut host, Some((&mut access, &actor)), &[1]);
    assert!(again.is_empty(), "no second toast: {again:?}");
    host.write_fails = false;
    write_through(&mut host, Some((&mut access, &actor)), &[1]);
    assert!(!host.book.tab_state(1).unwrap().modified);
    assert!(host.book.failed_writes().is_empty());
}

#[test]
fn a_failed_explicit_timeframe_capture_retries_without_saving_other_legacy_tabs() {
    let (mut host, _, _) = autosaving();
    for (tab, name) in [(1, "Fast"), (2, "Slow")] {
        host.book.save_as(tab, name).unwrap();
        let mut live = host.book.tab_copy(tab).unwrap().clone();
        live.panes[0].bars = Some("time:60000".to_owned());
        host.book.settle_tab(tab, &live);
    }
    assert!(host.book.autosave_winners(&[1, 2], 2).is_empty());
    host.write_fails = true;
    assert!(save_tab_to(&mut host, 1).is_err());
    assert!(host.book.tab_state(1).unwrap().modified);
    assert_eq!(host.book.unsynced(1), Some(Unsynced::Failed));
    assert_eq!(host.book.failed_writes(), [1]);
    let due = host.book.autosave_winners(&[1, 2], 2);
    assert_eq!(due, [1]);
    host.write_fails = false;
    let _ = write_through::<_, FakeAccess>(&mut host, None, &due);
    assert_eq!(host.writes, 1);
    assert!(host.book.failed_writes().is_empty());
    assert!(!host.book.tab_state(1).unwrap().modified);
    assert_eq!(
        host.book.recipe("Fast").unwrap().panes[0].bars.as_deref(),
        Some("time:60000")
    );
    assert_eq!(host.book.recipe("Slow").unwrap().panes[0].bars, None);
}

/// Turning autosave on where one save fails: the setting stays on, the save
/// that landed and the setting are journaled, and the answer is the failure
/// naming both, with the failed tab marked and owed a retry.
#[test]
fn autosave_on_with_a_save_failing_journals_what_landed() {
    let (mut host, mut access, actor) = parts();
    share_editable_workspace(&mut host);
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "tab_id": "2", "name": "Solo" }),
    )
    .unwrap();
    access.events.clear();
    edit(&mut host, 1);
    edit(&mut host, 2);
    host.book_writes_left = Some(1);
    let on = json!({ "on": true });
    let error =
        on_book::<WorkspaceAutosaveInput, _, _>(&mut host, &mut access, &actor, &on).unwrap_err();
    let details = error.context.details.clone().unwrap();
    assert_eq!(details["code"], WRITE_FAILED_CODE);
    assert_eq!(details["auto_save"], true);
    assert_eq!(details["saved"], json!(["Shared"]));
    let kinds: Vec<_> = rows(&access).into_iter().map(|row| row.1).collect();
    assert_eq!(
        kinds,
        [
            WORKSPACE_AUTOSAVE_SET_EVENT_KIND,
            WORKSPACE_SAVED_EVENT_KIND
        ]
    );
    assert!(host.book.autosave(), "the state the journal names");
    assert!(!host.book.tab_state(1).unwrap().modified);
    assert!(
        host.book.tab_state(2).unwrap().modified,
        "Solo did not land"
    );
    assert_eq!(host.book.failed_writes(), [2]);
    host.book_writes_left = None;
    let retried =
        on_book::<WorkspaceAutosaveInput, _, _>(&mut host, &mut access, &actor, &on).unwrap();
    assert_eq!(
        (
            retried["changed"].clone(),
            retried["saved"][0]["workspace"].clone()
        ),
        (json!(false), json!("Solo"))
    );
    assert!(!host.book.tab_state(2).unwrap().modified);
}

/// Turning autosave on with two tabs on one workspace both edited: the
/// active tab's copy is written, and the other keeps its edits, marked.
#[test]
fn autosave_on_writes_one_tab_per_workspace_and_marks_the_other() {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    on_book::<TabWorkspaceSetInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "tab_id": "2", "name": "Scalp" }),
    )
    .unwrap();
    edit_to(&mut host, 1, "heatmap");
    edit_to(&mut host, 2, "volume");
    let on = on_book::<WorkspaceAutosaveInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "on": true }),
    )
    .unwrap();
    assert_eq!(
        on["saved"].as_array().unwrap().len(),
        1,
        "one write per workspace"
    );
    let style = |book: &WorkspaceBook| {
        book.recipe("Scalp")
            .unwrap()
            .setting(0, "footprint_style")
            .and_then(|style| style.as_str())
            .map(str::to_owned)
    };
    assert_eq!(
        style(&host.book).as_deref(),
        Some("heatmap"),
        "the active tab won"
    );
    assert!(host.book.differs(2));
    assert_eq!(host.book.unsynced(2), Some(Unsynced::Outvoted));
    assert!(
        host.book.tab_state(2).unwrap().modified,
        "never differing unmarked"
    );
}

fn scalp_style(host: &FakeHost) -> Option<String> {
    host.book
        .recipe("Scalp")
        .unwrap()
        .setting(0, "footprint_style")
        .and_then(|style| style.as_str())
        .map(str::to_owned)
}

/// Tabs 1 and 2 on Scalp, tab 1 on heatmap and tab 2 on volume, then autosave
/// on: tab 1 (active) won Scalp and tab 2 holds its copy, outvoted.
fn outvoted_on_scalp() -> (FakeHost, FakeAccess, ActorContext) {
    let (mut host, mut access, actor) = parts();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let value = json!({ "tab_id": "2", "name": "Scalp" });
    on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    edit_to(&mut host, 1, "heatmap");
    edit_to(&mut host, 2, "volume");
    on_book::<WorkspaceAutosaveInput, _, _>(&mut host, &mut access, &actor, &json!({ "on": true }))
        .unwrap();
    assert_eq!(scalp_style(&host).as_deref(), Some("heatmap"));
    access.events.clear();
    (host, access, actor)
}

/// Closing the outvoted tab asks, and Close without saving leaves the
/// winner's Scalp as it was: nothing is written implicitly.
#[test]
fn closing_an_outvoted_tab_asks_and_never_overwrites_the_winner() {
    let (mut host, mut access, actor) = outvoted_on_scalp();
    let writes = host.writes;
    let refused =
        on_book::<TabCloseInput, _, _>(&mut host, &mut access, &actor, &json!({ "tab_id": "2" }))
            .unwrap_err();
    assert_eq!(detail(&refused), UNSAVED_EDITS_CODE);
    assert_eq!(scalp_style(&host).as_deref(), Some("heatmap"));
    assert_eq!(host.tabs, [1, 2]);
    let value = json!({ "tab_id": "2", "save": false });
    on_book::<TabCloseInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(host.closed, [2]);
    assert_eq!(scalp_style(&host).as_deref(), Some("heatmap"));
    assert_eq!(host.writes, writes, "nothing written");
}

/// A switch asks over the outvoted copy, as over a held edit; told to
/// discard, it drops the copy, says so and keeps the winner.
#[test]
fn switching_an_outvoted_tab_drops_its_copy_and_keeps_the_winner() {
    let (mut host, mut access, actor) = outvoted_on_scalp();
    let value = json!({ "tab_id": "2", "name": DEFAULT_WORKSPACE });
    let asked =
        on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(detail(&asked), UNSAVED_EDITS_CODE);
    let value = json!({ "tab_id": "2", "name": DEFAULT_WORKSPACE, "edits": "discard" });
    let moved =
        on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    assert_eq!(moved["dropped_edits"], true);
    assert_eq!(scalp_style(&host).as_deref(), Some("heatmap"));
}

/// An exit asks for the outvoted tab; its Close without saving keeps Scalp.
#[test]
fn an_exit_with_autosave_on_asks_for_an_outvoted_tab() {
    let (mut host, mut access, actor) = outvoted_on_scalp();
    let mut menu = WorkspaceMenuState::default();
    let exit = WorkspaceCommand::Close(CloseScope::App, vec![1, 2]);
    row(&mut host, &mut access, &actor, &mut menu, exit);
    assert_eq!(close_prompt(&menu.close).unwrap().title, "Close SYM2");
    let discard = CloseAnswer::CloseWithoutSaving;
    answer(&mut host, &mut access, &actor, &mut menu, discard);
    assert!(menu.close.take_exit());
    assert_eq!(scalp_style(&host).as_deref(), Some("heatmap"));
}

/// Two tabs on one workspace both on their way, autosave on, then exit: one
/// copy is written (the lowest id's, as no tab is active here), never both in
/// strip order, and the other tab asks.
#[test]
fn an_exit_writes_one_pending_copy_per_workspace_and_asks_for_the_other() {
    let (mut host, mut access, actor) = autosaving();
    on_book::<WorkspaceSaveAsInput, _, _>(
        &mut host,
        &mut access,
        &actor,
        &json!({ "name": "Scalp" }),
    )
    .unwrap();
    let value = json!({ "tab_id": "2", "name": "Scalp" });
    on_book::<TabWorkspaceSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    edit_to(&mut host, 1, "heatmap");
    edit_to(&mut host, 2, "volume");
    let mut menu = WorkspaceMenuState::default();
    let exit = WorkspaceCommand::Close(CloseScope::App, vec![1, 2]);
    row(&mut host, &mut access, &actor, &mut menu, exit);
    let prompt = close_prompt(&menu.close).expect("the copy not written asks");
    assert_eq!(prompt.title, "Close SYM2");
    let discard = CloseAnswer::CloseWithoutSaving;
    answer(&mut host, &mut access, &actor, &mut menu, discard);
    assert!(menu.close.take_exit());
    assert_eq!(scalp_style(&host).as_deref(), Some("heatmap"));
}

/// A failed recipe write does not attempt layout persistence or touch drawings.
#[test]
fn a_save_whose_recipe_write_fails_writes_no_drawing() {
    let (mut host, mut access, actor) = parts();
    share_editable_workspace(&mut host);
    with_paused_drawing(&mut host);
    edit(&mut host, 1);
    host.write_fails = true;
    let value = json!({ "tab_id": "1" });
    let error = on_book::<SaveTo, _, _>(&mut host, &mut access, &actor, &value).unwrap_err();
    assert_eq!(detail(&error), WRITE_FAILED_CODE);
    assert_eq!(host.layout_writes, 0);
    assert_paused_snapshot(&host);
    assert!(host.book.tab_state(1).unwrap().modified);
}

/// The window's last tab: the strip's close asks nothing (the close would be
/// refused, so a Save answer would be thrown away), writes nothing and keeps
/// the tab and its edits.
#[test]
fn the_window_s_last_tab_asks_nothing_and_keeps_its_edits() {
    let (mut host, mut access, actor) = parts();
    host.tabs = vec![1];
    edit(&mut host, 1);
    let mut menu = WorkspaceMenuState::default();
    let close_one = WorkspaceCommand::Close(CloseScope::Tabs, vec![1]);
    assert_eq!(
        row(&mut host, &mut access, &actor, &mut menu, close_one),
        None
    );
    assert!(
        close_prompt(&menu.close).is_none(),
        "no question to throw away"
    );
    assert_eq!((host.writes, host.closed.len()), (0, 0));
    assert!(host.book.tab_state(1).unwrap().modified);
    assert!(
        menu.close.request(CloseScope::Tabs, [1]),
        "nothing in flight"
    );
}

/// Two workspaces match the asked colour (one Cobalt's Light value, one its
/// Dark value): refused even with `swap`, both named, nothing to give back.
#[test]
fn colour_set_names_every_owner_when_two_hold_the_colour() {
    let (mut host, mut access, actor) = parts();
    for name in ["A", "B", "C"] {
        on_book::<WorkspaceSaveAsInput, _, _>(
            &mut host,
            &mut access,
            &actor,
            &json!({ "name": name }),
        )
        .unwrap();
    }
    for (name, colour) in [("A", "#2F5BD8"), ("B", "#7393F5")] {
        let value = json!({ "name": name, "colour": colour });
        on_book::<WorkspaceColourSetInput, _, _>(&mut host, &mut access, &actor, &value).unwrap();
    }
    let writes = host.writes;
    let value = json!({ "name": "C", "colour": "cobalt", "swap": true });
    let refused = on_book::<WorkspaceColourSetInput, _, _>(&mut host, &mut access, &actor, &value)
        .unwrap_err();
    assert_eq!(detail(&refused), "workspace.colour_taken");
    let details = refused.context.details.as_ref().unwrap();
    assert_eq!(details["owners"], json!(["A", "B"]));
    assert!(details.get("owner_would_get").is_none(), "{details}");
    assert!(refused.message.contains("A and B"), "{}", refused.message);
    assert_eq!(host.writes, writes, "nothing written");
}

#[path = "workspace_book/switch_tests.rs"]
mod switch_tests;

/// A window that lends no workspaces.
struct Bare;

impl crate::lend::Lend<Workspaces> for Bare {
    fn lend(&mut self) -> Option<Box<dyn WorkspaceOwner + '_>> {
        None
    }
}

/// Every registered call reaches the book through the window's lend, so a
/// window that lends none answers unavailable to each of them.
#[test]
fn a_window_without_workspaces_answers_every_call_unavailable() {
    let mut registry = quantick_control_host::actions::ActionRegistry::<Bare, FakeAccess>::new();
    register(&mut registry).unwrap();
    let (mut access, actor) = (FakeAccess::with_budget(0), FakeWindow::assistant());
    let ids: Vec<String> = registry.descriptors().map(|d| d.id.to_string()).collect();
    assert!(ids.len() > 10, "{ids:?}");
    // The dock decodes a call's input before it reaches the lend.
    let asked = |id: &str| match id {
        "tab.workspace.set"
        | "workspace.save_as"
        | "workspace.delete"
        | "workspace.delete.undo" => {
            json!({"name": "A"})
        }
        "workspace.dialog.open" => json!({"mode": "manage"}),
        "workspace.colour.popover" => json!({"act": "open"}),
        "workspace.rename" => json!({"name": "A", "to": "B"}),
        "workspace.colour.set" => json!({"name": "A", "colour": "sky"}),
        "workspace.autosave.set" => json!({"on": true}),
        _ => json!({}),
    };
    for id in ids {
        let handler = registry.lookup(&id, 1).unwrap().handler;
        let refused = handler(&mut Bare, &mut access, &actor, &asked(&id)).unwrap_err();
        assert_eq!(refused.message, "the workspaces are unavailable", "{id}");
    }
    assert!(access.events.is_empty());
}
