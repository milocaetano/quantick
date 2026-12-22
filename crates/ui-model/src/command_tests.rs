use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_chart_interaction::tool_rail::ToolboxDock;
use quantick_control_wire::window_menu::RowId;
use quantick_layers::ChartLayer;
use quantick_session::window_act::WindowAct;
use quantick_workspace::dock::DockTab;

use super::{flow_settings_call, of_pane_ask, window_act_of_row};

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
fn an_order_flow_panel_ask_maps_to_the_call_that_leaves_the_panel_as_asked() {
    let (open, close) = ("orderflow.settings.open", "orderflow.settings.close");
    let tab = serde_json::json!({ "tab_id": "4" });
    let on = |section: &str| serde_json::json!({ "tab_id": "4", "section": section });
    let toggle = PaneAsk::ToggleFlowSettings;
    let rows = [
        (toggle, false, Some((open, tab.clone()))),
        (toggle, true, Some((close, tab))),
        (
            PaneAsk::LayerTab(ChartLayer::Heatmap),
            true,
            Some((open, on("l2"))),
        ),
        (
            PaneAsk::LayerTab(ChartLayer::Bubbles),
            false,
            Some((open, on("bubbles"))),
        ),
        (PaneAsk::FootprintSettings, false, None),
    ];
    for (ask, shown, call) in rows {
        let asked = flow_settings_call(ask, 4, shown).map(|call| (call.id, call.input));
        assert_eq!(asked, call, "{ask:?}, open {shown}");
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
