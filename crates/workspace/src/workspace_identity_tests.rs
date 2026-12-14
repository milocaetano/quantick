use super::*;
use crate::workspace_book::parse_book;

#[test]
fn an_arriving_tab_has_no_drawing_scope_until_adopted() {
    let mut book = WorkspaceBook::default();
    assert_eq!(book.drawing_scope(7, LayoutId(3)), None);
    book.open_tab(7);
    assert_eq!(
        book.drawing_scope(7, LayoutId(3)).unwrap().workspace,
        book.workspace_id("Default").unwrap()
    );
}

#[test]
fn identities_follow_renames_restart_and_delete_undo_without_reuse() {
    let mut book = WorkspaceBook::default();
    book.open_tab(7);
    book.save_as(7, "One").unwrap();
    let id = book.workspace_id("One").unwrap();
    book.rename("One", "Two").unwrap();
    assert_eq!(book.workspace_id("Two"), Some(id));
    let mut book = parse_book(&toml::to_string(&book).unwrap()).unwrap();
    assert_eq!(book.workspace_id("Two"), Some(id));
    book.delete_at("Two", 0).unwrap();
    book.undo_delete("Two", 1).unwrap();
    assert_eq!(book.workspace_id("Two"), Some(id));
    book.delete("Two").unwrap();
    book.open_tab(7);
    book.save_as(7, "Two").unwrap();
    assert_ne!(book.workspace_id("Two"), Some(id));
}

#[test]
fn revert_and_its_undo_keep_ownership_through_a_rename_without_saving_the_copy() {
    use crate::workspace_recipe::WorkspaceRecipe;

    let mut book = WorkspaceBook::default();
    book.open_tab(7);
    let saved = WorkspaceRecipe {
        split_fraction: Some(0.5),
        ..Default::default()
    };
    book.observe(7, &saved).unwrap();
    book.save_as(7, "Scalp").unwrap();
    let scope = book.drawing_scope(7, LayoutId(3)).unwrap();
    let mut opened = saved.clone();
    opened.panes[0].bars = Some("tick:500".to_owned());
    book.settle_tab(7, &opened);
    let mut edit = opened.clone();
    edit.panes[0].bars = Some("tick:2000".to_owned());
    edit.split_fraction = Some(0.7);
    book.observe(7, &edit).unwrap();

    assert!(book.revert(7).unwrap().changed);
    assert_eq!(book.tab_copy(7), Some(&opened));
    book.rename("Scalp", "Renamed").unwrap();
    assert_eq!(book.drawing_scope(7, scope.layout), Some(scope));
    assert!(book.undo_revert(7).unwrap().changed);
    assert_eq!(book.tab_copy(7), Some(&edit));
    assert_eq!(book.drawing_scope(7, scope.layout), Some(scope));
    let reopened = parse_book(&toml::to_string(&book).unwrap()).unwrap();
    assert_eq!(reopened.workspace_id("Renamed"), Some(scope.workspace));
    assert_eq!(reopened.recipe("Renamed"), Some(&saved));
    assert!(!reopened.autosave());
}
