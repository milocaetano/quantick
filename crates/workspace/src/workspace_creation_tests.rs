use super::*;
#[test]
fn creating_parks_edits_and_revisiting_restores_them_without_saving_over_the_recipe() {
    let mut book = WorkspaceBook::default();
    book.open_tab(1);
    book.save_as(1, "Work").unwrap();
    let saved = book.recipe("Work").unwrap().clone();
    let mut edited = saved.clone();
    edited.panes[0].layers.insert("volume".to_owned(), false);
    book.observe(1, &edited).unwrap();
    let created = book
        .create_with(
            1,
            "",
            None,
            WorkspaceCreation {
                charts: 3,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(!created.dropped_edits);
    assert_eq!(book.recipe("Work"), Some(&saved));
    assert_eq!(book.tab_copy(1).unwrap().context_panes().len(), 3);
    let mut saved_tab: super::super::SavedTab = toml::from_str(
        "feed='test'
symbol='ABC'
layout='time'
flow_bars='tick:50'
time_bars='time:1m'",
    )
    .unwrap();
    book.stamp_saved_tab(1, &mut saved_tab);
    let mut book = super::super::parse_book(&toml::to_string(&book).unwrap()).unwrap();
    let saved_tab = toml::from_str(&toml::to_string(&saved_tab).unwrap()).unwrap();
    let name = book.restore_saved_workspace(1, &saved_tab).unwrap();
    book.restore_tab(1, &name, saved_tab.workspace_copy);
    let copy = book.tab_copy(1).unwrap();
    assert_eq!(copy.context_panes().len(), 3);
    assert!(copy.reset_presentation);
    assert_eq!(copy.candle_styles.as_deref(), Some([].as_slice()));
    let pristine = WorkspaceRecipe::default();
    assert!(pristine.is_factory());
    assert!(pristine.clone().with_unshown_of(&pristine).is_factory());
    assert_eq!(
        pristine.with_unshown_of(copy).candle_styles,
        Some(Vec::new())
    );
    book.set(1, "Work").unwrap();
    assert_eq!(book.tab_copy(1), Some(&edited));
    assert!(book.tab_state(1).unwrap().modified);
    assert!(book.autosave_winners(&[1], 1).is_empty());
}

#[test]
fn creating_parks_a_failed_inherited_interval_for_explicit_retry() {
    let mut book = WorkspaceBook::default();
    book.open_tab(1);
    let mut legacy = WorkspaceRecipe::default();
    legacy.panes[0].layers.insert("volume".into(), false);
    book.observe(1, &legacy).unwrap();
    book.save_as(1, "Legacy").unwrap();
    let mut live = legacy.clone();
    live.panes[0].bars = Some("time:60000".into());
    book.settle_tab(1, &live);
    assert!(book.captures_inherited_bars(1));
    book.note_write_failed(1);
    book.create(1, "New").unwrap();
    assert_eq!(
        book.tab_copy(1).unwrap().panes[0].bars.as_deref(),
        Some("time:300000")
    );
    book.set(1, "Legacy").unwrap();
    assert!(book.tab_state(1).unwrap().modified);
    assert_eq!(book.tab_copy(1).unwrap().panes[0].bars, live.panes[0].bars);
    assert!(book.autosave_winners(&[1], 1).is_empty());
    assert!(book.save_to(1).unwrap().changed);
    assert_eq!(
        book.recipe("Legacy").unwrap().panes[0].bars,
        live.panes[0].bars
    );
    assert!(!book.save_to(1).unwrap().changed);
}

#[test]
fn parked_edits_belong_to_the_deleted_workspace_and_the_original_desk_tab() {
    let mut book = WorkspaceBook::default();
    book.open_tab(1);
    book.create(1, "Original").unwrap();
    let mut edit = book.tab_copy(1).unwrap().clone();
    edit.panes[0].layers.insert("volume".into(), false);
    book.observe(1, &edit).unwrap();
    book.create(1, "Other").unwrap();

    let mut replaced = book.clone();
    let saved = toml::from_str(
        "feed='f'\nsymbol='s'\nlayout='time'\nflow_bars='tick:50'\ntime_bars='time:1m'",
    )
    .unwrap();
    replaced.restore_saved_workspace(1, &saved);
    replaced.set(1, "Original").unwrap();
    assert_eq!(replaced.tab_copy(1), replaced.recipe("Original"));

    book.delete_at("Original", 0).unwrap();
    let mut reused = book.clone();
    reused.close_tab(1);
    reused.open_tab(1);
    reused.undo_delete("Original", 1).unwrap();
    reused.set(1, "Original").unwrap();
    assert_eq!(reused.tab_copy(1), reused.recipe("Original"));

    let mut undone = book.clone();
    undone.undo_delete("Original", 1).unwrap();
    undone.set(1, "Original").unwrap();
    assert_eq!(undone.tab_copy(1), Some(&edit));

    book.open_tab(2);
    book.create(2, "Original").unwrap();
    book.set(1, "Original").unwrap();
    assert_eq!(book.tab_copy(1), book.recipe("Original"));
}

#[test]
fn starter_uses_layout_one_when_its_name_is_free() {
    let mut book = crate::layout_document::LayoutBook::default();
    book.rename(book.active_id(), "Layout 9").unwrap();
    let first = book.workspace_starter().unwrap();
    assert_eq!(book.get(first).unwrap().name, "Layout 1");
    assert_eq!(book.workspace_starter().unwrap(), first);
}

#[test]
fn counts_and_intervals_are_validated_before_creating_anything() {
    let mut book = WorkspaceBook::default();
    for charts in [1, 3, 8] {
        let name = book
            .create_recipe(
                "",
                None,
                WorkspaceCreation {
                    charts,
                    timeframe_ms: 60_000,
                },
            )
            .unwrap();
        let recipe = book.recipe(&name).unwrap();
        assert_eq!(recipe.canvas_state().panes().len(), charts);
        assert_eq!(recipe.context_panes().len(), charts);
        assert!(
            recipe.context_panes().iter().all(
                |pane| pane.indicators.is_empty() && pane.bars.as_deref() == Some("time:60000")
            )
        );
    }
    let before = book.clone();
    for creation in [
        WorkspaceCreation {
            charts: 0,
            ..Default::default()
        },
        WorkspaceCreation {
            charts: 9,
            ..Default::default()
        },
        WorkspaceCreation {
            timeframe_ms: 0,
            ..Default::default()
        },
    ] {
        assert_eq!(
            book.create_recipe("", None, creation),
            Err(WorkspaceRefusal::CreationInvalid)
        );
        assert_eq!(book, before);
    }
}
