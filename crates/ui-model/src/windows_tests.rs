//! A window added to the table in test code only reaches the menu row with no
//! other edit; `window.open` is the handlers' test.
use crate::chrome_menu_bar::{Action, Node, window_rows};
use quantick_control_wire::windows::{MenuSection, Window};

/// A window added in test code only.
static TABLE: &[Window] = &[Window {
    id: "test_window",
    label: "Test window\u{2026}",
    hover: Some("A window only this test has"),
    sections: &[MenuSection::Help],
    capability_id: "window.help.open",
}];

#[test]
fn a_new_row_reaches_the_menu() {
    let rows = window_rows(TABLE, MenuSection::Help);
    let [Node::Row(row)] = &rows[..] else {
        panic!("one menu row: {rows:?}");
    };
    assert_eq!(
        (row.label.as_str(), &row.action),
        ("Test window\u{2026}", &Action::Window("test_window"))
    );
    assert!(
        window_rows(TABLE, MenuSection::Root).is_empty(),
        "its section only"
    );
}

#[test]
fn the_replay_rows_open_the_browser_once() {
    use crate::replay_browser::{Intent, asked};
    let mut windows = std::collections::BTreeSet::from(["replay_format_help", "discipline"]);
    let opened: Vec<_> = asked(&mut windows).collect();
    assert!(matches!(opened[..], [Intent::OpenFormatHelp]), "{opened:?}");
    assert_eq!(
        windows,
        ["discipline"].into(),
        "the other windows keep their asks"
    );
}
