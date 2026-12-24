use super::*;
use crate::arrangement_adapter::arrangement_adapter_tests::Desk;
use quantick_chart_interaction::pane::PaneSide;
use quantick_engine::BarSpec;

/// The rule the pane's selector retained, not the registry's, on the tab and
/// the pane the trader is on.
#[test]
fn show_as_trades_calls_for_the_focused_panes_retained_rule_on_the_active_tab() {
    let mut desk = Desk::new();
    desk.adopt("ETHUSDT", None);
    let tab_id = desk.tabs.active_id();
    let tab = desk.tabs.runtime_mut(desk.tabs.active_index());
    tab.flow_pane.spec.set(BarSpec::Trades(7));
    tab.flow_pane.spec.set(BarSpec::Tick(50));
    assert_eq!(tab.focused_side(), PaneSide::Flow);
    let call = show_as_trades(&desk.tabs);
    assert_eq!(call.id, "layout.pane.set_bar_spec");
    let asked =
        serde_json::json!({ "tab_id": tab_id.to_string(), "pane": "0", "spec": "trades:7" });
    assert_eq!(call.input, asked);
}
