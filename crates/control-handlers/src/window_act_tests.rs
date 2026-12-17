use super::*;

#[test]
fn each_surface_row_maps_to_its_act_and_the_rest_to_none() {
    let rows = [
        (
            RowId::DockTrades,
            Some(WindowAct::OpenDockTab(DockTab::Trades)),
        ),
        (
            RowId::ToolbarBottom,
            Some(WindowAct::SetToolboxDock(ToolboxDock::Bottom)),
        ),
        (RowId::ToolbarHidden, Some(WindowAct::ToggleToolbox)),
        (RowId::TogglePanels, Some(WindowAct::ToggleDock)),
        (RowId::CloseReplay, Some(WindowAct::CloseReplay)),
        (RowId::ResetStartupDesk, Some(WindowAct::ResetStartupDesk)),
        (RowId::Settings, None),
        (RowId::SaveDesk, None),
    ];
    for (row, act) in rows {
        assert_eq!(of_row(row), act, "row {row:?}");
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
