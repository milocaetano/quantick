use super::*;
use crate::scratch::ScratchDir;
use quantick_workspace::indicator_document::{SavedIndicator, SavedKind};
use quantick_workspace::workspace_recipe::DeclaredLayout;
use quantick_workspace::write_refusal::{WritesRefused, refuse_writes_on_this_thread};

fn saved_book() -> WorkspaceBook {
    let mut book = WorkspaceBook::default();
    book.open_tab(1);
    book.save_as(1, "Scalp").unwrap();
    book
}

#[test]
fn live_canvas_dirty_state_uses_the_save_and_autosave_policy() {
    let dir = ScratchDir::new("canvas-dirty-owner");
    let mut store = WorkspaceBookStore::open_beside(&dir.join("layouts.toml"));
    store.book_mut().open_tab(7);
    store.book_mut().save_as(7, "Scalp").unwrap();
    let saved = store.saved_recipe(7).unwrap().clone();
    assert_eq!(store.saved_recipe(7), store.book().recipe("Scalp"));
    store.set_autosave(false);
    assert!(!store.unsaved(7, None));
    assert!(!store.unsaved(7, Some(saved.clone())));
    let mut changed = saved;
    changed.canvas = Some(quantick_workspace::canvas::CanvasState::from_preset(
        quantick_workspace::canvas::preset("charts-4").unwrap(),
    ));
    assert!(store.unsaved(7, Some(changed.clone())));
    store.set_autosave(true);
    assert!(!store.unsaved(7, Some(changed)));
}

/// Two panes on one layout show one set: the pane that took the other's reads
/// as saved until the trader edits it.
#[test]
fn a_pane_showing_its_layout_mates_set_reads_as_saved() {
    let dir = ScratchDir::new("joined-pane-clean");
    let mut store = WorkspaceBookStore::open_beside(&dir.join("layouts.toml"));
    store.set_autosave(false);
    let holding = |sets: [&str; 2]| {
        let mut recipe = WorkspaceRecipe::new_tab_arrangement(DeclaredLayout::TimeAndFlow, &[]);
        for (pane, id) in recipe.panes.iter_mut().zip(sets) {
            pane.indicators = vec![SavedIndicator {
                kind: SavedKind::native(id),
                hidden: false,
                mouse_vertical_line: false,
                inputs: Vec::new(),
                plot_styles: Vec::new(),
            }];
        }
        recipe
    };
    let saved = holding(["native.cvd", "native.ema"]);
    store.book_mut().open_tab(7);
    store.book_mut().observe(7, &saved).unwrap();
    store.book_mut().save_as(7, "Pair").unwrap();
    let shown = holding(["native.cvd", "native.cvd"]);
    store.sync_mut().settle(7, shown.clone());
    store.sync_mut().note_joined(7, &saved, |_, _| false);
    assert!(!store.unsaved(7, Some(shown)));
    assert!(store.unsaved(7, Some(holding(["native.rsi", "native.rsi"]))));
}

#[test]
fn the_file_sits_beside_the_layouts_and_round_trips_without_tab_state() {
    let dir = ScratchDir::new("workspaces-round-trip");
    let path = path_beside(&dir.join("layouts.toml"));
    assert_eq!(path, dir.join(WORKSPACES_FILE));
    assert_eq!(load(&path), (WorkspaceBook::default(), false));
    save(&path, &saved_book()).unwrap();
    let (book, blocked) = load(&path);
    assert!(!blocked);
    assert!(book.recipe("Scalp").is_some());
    assert_eq!(book.tab_state(1), None, "tab state lives in the desk");
    assert!(validate(&std::fs::read_to_string(&path).unwrap()).is_ok());
}

#[test]
fn the_store_reads_a_stranger_as_clean_default_and_writes_beside_the_layouts() {
    let dir = ScratchDir::new("workspaces-store");
    let mut store = WorkspaceBookStore::open_beside(&dir.join("layouts.toml"));
    assert_eq!(store.tab_row(7), ("Default".to_owned(), false));
    store.book_mut().open_tab(7);
    store.book_mut().save_as(7, "Scalp").unwrap();
    assert_eq!(store.tab_row(7), ("Scalp".to_owned(), false));
    store.persist().unwrap();
    let reopened = WorkspaceBookStore::open_beside(&dir.join("layouts.toml"));
    assert!(reopened.book().recipe("Scalp").is_some());
}

/// A tab reads "cvd.pine" back as "cvd.js"; the workspace that saved the old
/// name must not make that an edit.
#[test]
fn a_workspace_saved_under_a_retired_name_opens_unedited() {
    let dir = ScratchDir::new("workspaces-retired-name");
    let path = dir.join(WORKSPACES_FILE);
    let holding = |name: &str| {
        let kind = SavedKind::Script {
            name: name.to_owned(),
        };
        let cvd = SavedIndicator {
            kind,
            hidden: false,
            mouse_vertical_line: false,
            inputs: Vec::new(),
            plot_styles: Vec::new(),
        };
        WorkspaceRecipe::new_tab_arrangement(DeclaredLayout::Flow, &[cvd])
    };
    let mut book = saved_book();
    book.restore_tab(1, "Scalp", Some(holding("cvd.pine")));
    book.save_to(1).unwrap();
    save(&path, &book).unwrap();
    let store = WorkspaceBookStore::open_at(path);
    let saved = store.book().recipe("Scalp").unwrap();
    assert!(saved.holds(&holding("cvd.js")), "{saved:?}");
}

/// The upkeep's word decides the write: nothing to save leaves the disk alone.
#[test]
fn the_store_writes_only_what_the_upkeep_asks_for() {
    let dir = ScratchDir::new("workspaces-upkeep-save");
    let mut store = WorkspaceBookStore::open_beside(&dir.join("layouts.toml"));
    store.book_mut().open_tab(7);
    store.book_mut().save_as(7, "Scalp").unwrap();
    store.save_upkeep(UpkeepSave::Nothing);
    assert!(!dir.join(WORKSPACES_FILE).exists());
    store.save_upkeep(UpkeepSave::SeededBook);
    let reopened = WorkspaceBookStore::open_beside(&dir.join("layouts.toml"));
    assert!(reopened.book().recipe("Scalp").is_some());
}

#[test]
fn drawing_writes_wait_for_workspace_identity_reservation_and_retry() {
    use quantick_workspace::layout_document::LayoutBook;
    use quantick_workspace::layout_store::LayoutStore;
    use quantick_workspace::market_settings::DrawingKey;
    let dir = ScratchDir::new("workspace-drawing-identity-retry");
    let path = dir.join("layouts.toml");
    let mut layouts = LayoutStore::new(LayoutBook::default(), path.clone(), false);
    let mut book = WorkspaceBookStore::open_beside(&path);
    book.book_mut().open_tab(1);
    let obstacle = book.path().with_extension("toml.tmp");
    std::fs::create_dir(&obstacle).unwrap();
    let now = Instant::now();
    book.bind_drawings(&mut layouts, now);
    let scope = book
        .book()
        .drawing_scope(1, layouts.book().active_id())
        .unwrap();
    let key = DrawingKey::of_pane("binance", "BTCUSDT".to_owned(), None).in_scope(scope);
    layouts.market_mut().set_drawing_autosave(&key, false, now);
    book.persist_drawings(&mut layouts, now, true);
    assert!(!layouts.market().path().exists());
    assert!(layouts.market().is_dirty());
    assert!(book.reserve_drawing_identities(&mut layouts, now).is_err());
    std::fs::remove_dir(obstacle).unwrap();
    book.persist_drawings(
        &mut layouts,
        now + quantick_workspace::layout_commit::LAYOUTS_SAVE_DEBOUNCE,
        false,
    );
    let saved = crate::market_settings::parse_settings(
        &std::fs::read_to_string(layouts.market().path()).unwrap(),
    )
    .unwrap();
    assert!(!saved.drawing_autosave(&key));
    assert_eq!(
        load(book.path()).0.workspace_id("Default"),
        Some(scope.workspace)
    );
    assert!(!layouts.market().is_dirty());
}

#[test]
fn a_blocked_store_refuses_with_the_reason_and_writes_nothing() {
    let dir = ScratchDir::new("workspaces-store-blocked");
    let path = dir.join(WORKSPACES_FILE);
    let store = WorkspaceBookStore {
        book: WorkspaceBook::default(),
        path: path.clone(),
        blocked: true,
        sync: TabRecipeSync::default(),
        drawing_reservation: Cell::new((0, None)),
        writer: None,
    };
    assert!(
        store
            .persist()
            .unwrap_err()
            .to_string()
            .contains("left untouched")
    );
    assert!(!path.exists());
}

#[test]
fn a_refused_file_is_set_aside_and_never_written_over() {
    let dir = ScratchDir::new("workspaces-refused");
    crate::versioned_store::fixture::assert_kept_through_a_save(
        &dir.join(WORKSPACES_FILE),
        |path| assert_eq!(load(path), (WorkspaceBook::default(), false)),
        |path| save(path, &saved_book()).unwrap(),
    );
    assert!(validate("not = [toml").is_err());
}

#[test]
fn a_refused_session_writes_nothing_and_says_why() {
    let dir = ScratchDir::new("workspaces-write-refused");
    let path = dir.join(WORKSPACES_FILE);
    refuse_writes_on_this_thread(Some(WritesRefused {
        hooks: vec!["QUANTICK_UI_STATE".to_owned()],
    }));
    let refused = save(&path, &saved_book());
    refuse_writes_on_this_thread(None);
    assert!(refused.unwrap_err().to_string().contains("saving is off"));
    assert!(!path.exists());
}

#[test]
fn a_failed_write_answers_the_reason_and_leaves_no_temp_file() {
    let dir = ScratchDir::new("workspaces-write-failed");
    let path = dir.join("no-such-folder").join(WORKSPACES_FILE);
    assert!(save(&path, &saved_book()).is_err());
    assert!(!path.with_extension("toml.tmp").exists());
}
