//! A window added to the table in test code only reaches the menu row, the
//! act, `window.open` and the harness hook with no other edit.
use crate::chrome_menu_bar::{Action, Node, window_rows};
use crate::harness::window_hook;
use quantick_control_handlers::window_act::WindowAct;
use quantick_control_handlers::window_surface::open_act;
use quantick_control_handlers::wire::windows::{MenuSection, Window};

/// A window added in test code only.
static TABLE: &[Window] = &[Window {
    id: "test_window",
    label: "Test window\u{2026}",
    hover: Some("A window only this test has"),
    sections: &[MenuSection::Help],
    capability_id: "window.help.open",
}];

#[test]
fn a_new_row_reaches_the_menu_the_act_the_call_and_the_hook() {
    let open = WindowAct::Open("test_window");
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
    assert_eq!(WindowAct::open("test_window", TABLE), Some(open.clone()));
    assert_eq!(open_act("test_window", TABLE).ok(), Some(open.clone()));
    let refused = open_act("nowhere", TABLE).expect_err("an unknown id");
    assert!(
        refused.message.contains("test_window"),
        "{}",
        refused.message
    );
    let hooked = window_hook(Some(" test_window, nowhere ".into()), None, TABLE);
    assert_eq!(hooked, [open]);
}

#[test]
fn the_discipline_alias_still_opens_its_window() {
    let table = quantick_control_handlers::wire::windows::WINDOWS;
    let opened = window_hook(None, Some("window"), table);
    assert_eq!(opened, [WindowAct::Open("discipline")]);
    assert!(
        window_hook(None, Some("card"), table).is_empty(),
        "the card is no window"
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
