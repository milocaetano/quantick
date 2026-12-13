use super::*;
use crate::layout_document::{LayoutBook, MAX_LAYOUTS};

#[test]
fn a_hook_entry_names_creates_once_or_leaves_the_pane() {
    let mut session = LayoutSession::new(LayoutBook::default());
    let (first, first_id) = (
        session.book().active().name.clone(),
        session.book().active_id(),
    );
    let (made, created) = session.hook_layout(1, "  Flow   read ").unwrap();
    assert!(created, "a name the book lacks is created");
    assert_eq!(session.book().get(made).unwrap().name, "Flow read");
    let rows = [
        (
            "an existing name is found, not created",
            0,
            first.as_str(),
            Some((first_id, false)),
        ),
        (
            "a created name is found the second time",
            2,
            "Flow read",
            Some((made, false)),
        ),
        ("an empty entry leaves the pane", 0, "  ", None),
        (
            "an address past the canvas is refused",
            MAX_CONTEXT_PANES + 1,
            "Never",
            None,
        ),
    ];
    for (row, pane, name, expected) in rows {
        assert_eq!(session.hook_layout(pane, name), expected, "{row}");
    }
    assert!(
        session.book().by_name("Never").is_none(),
        "refused before creating"
    );
}

#[test]
fn a_hook_entry_the_full_book_cannot_take_is_refused() {
    let mut session = LayoutSession::new(LayoutBook::default());
    while session.book().layouts().len() < MAX_LAYOUTS {
        let next = session.book().layouts().len();
        session.create(Some(&format!("L{next}"))).unwrap();
    }
    assert_eq!(session.hook_layout(0, "One more"), None);
    assert!(session.book().by_name("One more").is_none());
}
