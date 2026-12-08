//! The order-flow tab jobs: the workspace walks its tabs with its footprint
//! setup, its theme's lights and the panel folds, and lets each tab's panes
//! and panel answer; the window resolves the tab a settings call names.
use crate::app::control_host::WorkspaceRuntime;
use crate::pane::visit_orderflow_panes;
use quantick_control_handlers::orderflow::{OrderflowPaneEntry, OrderflowPort, PanelVisit};
impl OrderflowPort for WorkspaceRuntime {
    fn visit_orderflow_tabs(&self, visit: &mut dyn FnMut(u64, &[OrderflowPaneEntry<'_>])) {
        let window = self.footprint_config();
        for (tab_id, tab) in self.tabs().iter_with_ids() {
            visit_orderflow_panes(tab, window, |entries| visit(tab_id, entries));
        }
    }
    fn visit_orderflow_panels(&self, visit: &mut PanelVisit<'_>) {
        let (tabs, lit) = (self.tabs(), self.theme().has_lit_flow());
        for (tab_id, tab) in tabs.iter_with_ids() {
            let panel = (&tab.tape().settings_panel, lit);
            visit(tab_id, &tab.core.symbol, panel, tabs.panel_folds());
        }
    }
}
