use super::*;

#[test]
fn a_layout_delete_names_the_charts_that_move() {
    let quiet = Prompt::layout_delete("Scalp", 0);
    assert_eq!(quiet.body, "Delete \"Scalp\"?");
    assert_eq!(quiet.buttons[0], "Delete");
    assert_eq!(
        quiet.buttons[quiet.enter.unwrap()],
        "Cancel",
        "Enter never deletes"
    );
    assert_eq!(quiet.buttons[quiet.escape], "Cancel");
    let shown = Prompt::layout_delete("Scalp", 2).note.unwrap();
    assert!(shown.ends_with(" 2 chart(s) showing it move to the layout beside it."));
}
