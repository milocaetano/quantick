use super::*;

#[test]
fn a_pane_ask_maps_to_its_act_only_where_the_act_means_that_pane() {
    let rows = [
        (
            PaneAsk::Discipline,
            true,
            Some(WindowAct::Open("discipline")),
        ),
        (
            PaneAsk::Discipline,
            false,
            Some(WindowAct::Open("discipline")),
        ),
        (
            PaneAsk::IndicatorSettings(7),
            true,
            Some(WindowAct::OpenIndicatorSettings(7)),
        ),
        (PaneAsk::IndicatorSettings(7), false, None),
        (PaneAsk::HideIndicator(7), true, None),
        (PaneAsk::FootprintSettings, true, None),
    ];
    for (ask, focused, act) in rows {
        assert_eq!(of_pane_ask(ask, focused), act, "{ask:?}, focused {focused}");
    }
}

/// A window added to the table in test code only opens through `window.open`
/// with no other edit, and an unknown id is refused naming the ones there are.
#[test]
fn a_window_in_the_table_opens_by_its_id_alone() {
    use crate::window_surface::open_act;
    use quantick_control_wire::windows::{MenuSection, Window};
    static TABLE: &[Window] = &[Window {
        id: "test_window",
        label: "Test window\u{2026}",
        hover: Some("A window only this test has"),
        sections: &[MenuSection::Help],
        capability_id: "window.help.open",
    }];
    let open = open_act("test_window", TABLE).ok();
    assert_eq!(open, Some(WindowAct::Open("test_window")));
    let refused = open_act("nowhere", TABLE).expect_err("an unknown id");
    assert!(
        refused.message.contains("test_window"),
        "{}",
        refused.message
    );
}
