#![allow(clippy::unwrap_used)]
use super::*;
use crate::arrangement_adapter::arrangement_adapter_tests::Desk;
use quantick_chart_interaction::pane::PaneSide;
use quantick_engine::{BarSpec, DEFAULT_TIME_INTERVAL_MS};
use quantick_session::pane_stack::TabPane;
use quantick_session::tab::test_support::TestPane;
use quantick_workspace::canvas_layout::CanvasLayout;

/// The rule the pane's selector retained, not the registry's, on the tab and
/// the pane the trader is on.
#[test]
fn show_as_trades_calls_for_the_focused_panes_retained_rule_on_the_active_tab() {
    let mut desk = Desk::new();
    desk.adopt("ETHUSDT", None);
    let tab_id = desk.tabs.active_id();
    let tab = desk.tabs.runtime_mut(desk.tabs.active_index());
    let mut chart = TestPane::time(300, DEFAULT_TIME_INTERVAL_MS);
    chart.spec.set(BarSpec::Trades(9));
    chart.spec.set(BarSpec::Time(DEFAULT_TIME_INTERVAL_MS));
    tab.time_panes = vec![chart];
    tab.set_layout(CanvasLayout::TimeAndFlow);
    tab.flow_pane.spec.set(BarSpec::Trades(7));
    tab.flow_pane.spec.set(BarSpec::Tick(50));
    let rows = [
        (PaneSide::Flow, "0", "trades:7"),
        (PaneSide::Time(0), "1", "trades:9"),
    ];
    for (side, pane, spec) in rows {
        desk.tabs.by_id_mut(tab_id).unwrap().focus = side;
        let call = show_as_trades(&desk.tabs);
        assert_eq!(call.id, "layout.pane.set_bar_spec");
        let asked = serde_json::json!({ "tab_id": tab_id.to_string(), "pane": pane, "spec": spec });
        assert_eq!(call.input, asked);
    }
}
