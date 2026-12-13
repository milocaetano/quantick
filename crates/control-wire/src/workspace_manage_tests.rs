use super::*;
use serde_json::json;

#[test]
fn the_dialog_call_names_one_of_three_modes() {
    let read = |value| serde_json::from_value::<WorkspaceDialogOpenInput>(value);
    for (word, mode) in [
        ("save_as", WorkspaceDialog::SaveAs),
        ("new", WorkspaceDialog::New),
        ("manage", WorkspaceDialog::Manage),
    ] {
        let input = read(json!({ "mode": word })).unwrap();
        assert_eq!((input.mode, input.tab_id), (mode, None));
        assert_eq!(mode.word(), word);
    }
    let on = read(json!({"mode": "manage", "tab_id": "7"})).unwrap();
    assert_eq!(on.tab_id.map(WireU64::get), Some(7));
    assert!(read(json!({"mode": "rename"})).is_err());
    assert!(read(json!({})).is_err());
}

#[test]
fn the_undo_call_takes_a_name() {
    let input: WorkspaceDeleteUndoInput = serde_json::from_value(json!({"name": "Scalp"})).unwrap();
    assert_eq!(input.name, "Scalp");
    assert!(serde_json::from_value::<WorkspaceDeleteUndoInput>(json!({})).is_err());
}
