use super::*;

#[test]
fn only_the_delete_button_deletes() {
    let mut questions = Questions::default();
    assert_eq!(questions.row(1, false, false, false), None);
    assert_eq!(
        questions.row(2, true, false, false),
        Some(false),
        "a key keeps"
    );
    assert_eq!(
        questions.row(3, true, false, true),
        Some(false),
        "over a click"
    );
    assert_eq!(questions.row(4, false, true, false), Some(false));
    assert_eq!(questions.row(5, false, false, true), Some(true));
}

#[test]
fn a_question_belongs_to_the_name_it_was_raised_on() {
    let mut questions = Questions::default();
    assert!(!questions.asked(7, "Scalp", 1), "nothing asked");
    questions.ask(7, "Scalp", 1);
    assert!(questions.asked(7, "Scalp", 1));
    assert!(questions.asked(7, "Scalp", 2), "still shown");
    assert!(!questions.asked(7, "Flow", 3));
    assert!(!questions.asked(7, "Scalp", 3), "another name drops it");
    questions.ask(7, "Scalp", 4);
    questions.answered(7);
    assert!(!questions.asked(7, "Scalp", 5));
}

#[test]
fn a_question_that_left_the_screen_does_not_come_back() {
    let mut questions = Questions::default();
    questions.ask(7, "Scalp", 1);
    assert!(!questions.asked(7, "Scalp", 3), "not shown on pass 2");
    assert!(!questions.asked(7, "Scalp", 4));
}

#[test]
fn esc_is_a_standing_rows_until_it_is_answered_or_leaves() {
    let mut questions = Questions::default();
    assert!(!questions.pending(1));
    questions.row(1, false, false, false);
    assert!(questions.pending(2), "read before the row paints again");
    assert!(!questions.pending(3), "it left the screen");
    questions.row(3, false, false, false);
    questions.row(4, true, false, false);
    assert!(!questions.pending(4));
}
