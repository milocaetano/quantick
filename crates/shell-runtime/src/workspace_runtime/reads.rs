//! The workspace's read ports for the control plane: its appearance, chart
//! style, layouts and order-flow tabs, as the window's read lend hands them
//! to `quantick_control_handlers`' scopes.

use quantick_appearance::orderflow::OrderflowAppearance;
use quantick_chart::style::ChartStyle;
use quantick_control_handlers::orderflow::{OrderflowPort, PanelVisit};
use quantick_session::tab_shell::TabShell;
use quantick_stores::appearance::AppearanceStore;
use quantick_stores::footprint_config::FootprintConfig;

use super::WorkspaceRuntime;

impl<S: TabShell> quantick_control_handlers::appearance::AppearanceRead for WorkspaceRuntime<S> {
    fn appearance_store(&self) -> &AppearanceStore {
        &self.appearance
    }
}

impl<S: TabShell + 'static> quantick_control_handlers::market_tab::DrawingGestures
    for WorkspaceRuntime<S>
{
    fn drawing_gesture_on(&self, feed_id: &str, from: &str, to: &str) -> bool {
        self.layout_state().drawing_gesture_on(feed_id, from, to)
    }
}

impl<S: TabShell + 'static> quantick_control_handlers::chart::ChartPort for WorkspaceRuntime<S> {
    fn price_tag_progress(&self, tab_id: u64) -> bool {
        self.layout_state().bar_progress_on(tab_id)
    }

    fn chart_style(&self) -> &ChartStyle {
        &self.style
    }

    fn footprint_setup(&self) -> Option<&FootprintConfig> {
        Some(self.footprint_config())
    }
}

/// The theme a whole bubble look is dressed in.
impl<S: TabShell> quantick_control_handlers::bubble_pane::BubbleTheme<OrderflowAppearance>
    for WorkspaceRuntime<S>
{
    fn bubble_theme(&self) -> OrderflowAppearance {
        self.theme().orderflow
    }
}

/// The order-flow tab jobs: the workspace walks its tabs with its footprint
/// setup, its theme's lights and the panel folds, and lets each tab's panes
/// (read by the shell that owns them) and panel answer.
impl<S: TabShell> OrderflowPort for WorkspaceRuntime<S> {
    fn visit_orderflow_tabs(
        &self,
        visit: &mut dyn FnMut(u64, &[quantick_control_handlers::orderflow::OrderflowPaneEntry<'_>]),
    ) {
        let window = self.footprint_config();
        for (tab_id, tab) in self.tabs().iter_with_ids() {
            quantick_control_handlers::tab_doors::visit_orderflow_panes(tab, window, |entries| {
                visit(tab_id, entries);
            });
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
