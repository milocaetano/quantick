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

/// Enter alone presses the question's own answer; only Tab reaches another.
#[test]
fn tab_marks_the_answer_enter_presses() {
    use PromptKey::{Enter, Next, Previous};
    let asked = |enter| Prompt {
        buttons: ["Cancel", "Close without saving", "Save"]
            .map(str::to_owned)
            .to_vec(),
        enter,
        ..Prompt::layout_delete("Scalp", 0)
    };
    for (name, enter, marked, keys, expected) in [
        ("alone", Some(2), None, vec![Enter], (None, Some(2))),
        ("no safe answer", None, None, vec![Enter], (None, None)),
        ("back", Some(2), None, vec![Previous], (Some(1), None)),
        (
            "then Enter",
            Some(2),
            Some(1),
            vec![Enter],
            (Some(1), Some(1)),
        ),
        (
            "in one pass",
            Some(2),
            None,
            vec![Previous, Enter],
            (Some(1), Some(1)),
        ),
        (
            "Enter first",
            Some(2),
            None,
            vec![Enter, Previous],
            (None, Some(2)),
        ),
        ("round", Some(2), None, vec![Next, Next], (Some(1), None)),
        ("round back", Some(0), None, vec![Previous], (Some(2), None)),
        ("first of none", None, None, vec![Next], (Some(0), None)),
        ("last of none", None, None, vec![Previous], (Some(2), None)),
        ("nothing", Some(2), Some(1), vec![], (Some(1), None)),
    ] {
        assert_eq!(asked(enter).keyed(marked, keys), expected, "{name}");
    }
}
