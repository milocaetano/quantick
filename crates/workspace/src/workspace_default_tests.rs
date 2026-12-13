use super::*;
use crate::workspace_book::{WorkspaceRefusal, parse_book};

#[test]
fn template_refuses_direct_and_indirect_writes_and_autosave() {
    let mut book = WorkspaceBook::default();
    book.open_tab(1);
    let opened =
        WorkspaceRecipe::new_tab_arrangement(crate::workspace_recipe::DeclaredLayout::Time, &[]);
    book.settle_tab(1, &opened);
    let mut edited = opened.clone();
    edited.panes[0].bars = Some("time:300000".to_owned());
    edited.panes[0].layers.insert("candles".to_owned(), false);
    book.observe(1, &edited).unwrap();
    assert!(book.tab_state(1).unwrap().modified);
    assert!(book.unsaved_edits(1).is_some());
    assert_eq!(book.save_to(1), Err(WorkspaceRefusal::DefaultProtected));
    assert!(book.autosave_winners(&[1], 1).is_empty());
    assert!(!book.flushes(1));
    let colour = book.colour(DEFAULT_WORKSPACE).unwrap();
    assert_eq!(
        book.set_colour(DEFAULT_WORKSPACE, colour, false),
        Err(WorkspaceRefusal::DefaultProtected)
    );
    book.save_as(1, "Editable").unwrap();
    assert_eq!(
        book.set_colour("Editable", colour, true),
        Err(WorkspaceRefusal::DefaultProtected)
    );
    assert!(book.recipe(DEFAULT_WORKSPACE).unwrap().is_factory());
    assert_eq!(book.recipe("Editable"), Some(&edited));
}

#[test]
fn legacy_default_is_preserved_once_and_missing_default_is_recreated() {
    let text = "version = 1\n[colours]\nDefault = '#3A7BD5'\n[recipes.Default]\nlayout = 'time'\n";
    let book = parse_book(text).unwrap();
    assert!(book.recipe(DEFAULT_WORKSPACE).unwrap().is_factory());
    assert_eq!(
        book.renamed.get(DEFAULT_WORKSPACE).map(String::as_str),
        Some("Default copy 1")
    );
    assert_eq!(
        book.colour("Default copy 1"),
        Some(WorkspaceColour::Custom([58, 123, 213]))
    );
    let next = parse_book(&toml::to_string(&book).unwrap()).unwrap();
    assert_eq!(book, next);
    let mut reopened = next;
    let mut saved: SavedTab = toml::from_str(
        "feed='test'
symbol='ABC'
layout='time'
flow_bars='tick:50'
time_bars='time:1m'
workspace='Default'",
    )
    .unwrap();
    assert_eq!(
        reopened.restore_saved_workspace(1, &saved).as_deref(),
        Some("Default copy 1")
    );
    reopened.open_tab(2);
    reopened.stamp_saved_tab(2, &mut saved);
    assert_eq!(
        reopened.restore_saved_workspace(2, &saved).as_deref(),
        Some(DEFAULT_WORKSPACE)
    );
    assert!(
        parse_book("version = 1")
            .unwrap()
            .recipe(DEFAULT_WORKSPACE)
            .unwrap()
            .is_factory()
    );
}
