use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_chart_interaction::tool_rail::ToolboxDock;
use quantick_control_wire::window_menu::RowId;
use quantick_session::window_act::WindowAct;
use quantick_workspace::dock::DockTab;

use super::{of_pane_ask, window_act_of_row};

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
        assert_eq!(window_act_of_row(row), act, "row {row:?}");
    }
}
