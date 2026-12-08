//! A tab's panes as the order-flow scopes read them: each pane with its tab
//! and the window's footprint setup, and its view's last published frame.
use super::ChartPane;
use crate::footprint_config::FootprintConfig;
use crate::{control::pane_side_dto, orderflow_view::OrderflowView, tab::Tab};
use quantick_control_handlers::orderflow::{
    OpeningScaleSnapshot, OrderflowEngine, OrderflowPane, OrderflowPaneEntry,
};
use quantick_control_host::wire::PaneSideDto;
use quantick_ui_model::pane_menu_apply::PaneMenuFlow as _;

/// One pane read with its tab and the window's footprint setup.
struct OrderflowPaneRead<'a> {
    tab: &'a Tab,
    pane: &'a ChartPane,
    window: &'a FootprintConfig,
}

impl OrderflowPane for OrderflowPaneRead<'_> {
    fn pane_id(&self) -> u64 {
        self.pane.id
    }
    fn footprint_visible(&self) -> bool {
        self.pane.presentation.footprint.visible
    }
    fn footprint_overridden(&self) -> bool {
        self.pane.presentation.footprint.config.is_own()
    }
    fn footprint_config(&self) -> &FootprintConfig {
        self.pane.footprint_config(self.window)
    }
    fn opening_scale(&self) -> OpeningScaleSnapshot {
        let view = self.pane.orderflow.as_ref();
        OpeningScaleSnapshot {
            tape: view.map(|v| v.cached_config().volume_dots.ignore_opening_burst_in_scale),
            candle: view.is_some_and(OrderflowView::ignore_flow_opening),
        }
    }
    fn tape_age_at(&self, now_ms: i64) -> Option<i64> {
        self.tab.tape_age_at(now_ms)
    }
    fn engine(&self) -> Option<&dyn OrderflowEngine> {
        self.pane
            .orderflow
            .as_ref()
            .map(|view| &**view as &dyn OrderflowEngine)
    }
}

/// Hand `visit` the tab's panes in its order, each read against `window`.
pub(crate) fn visit_orderflow_panes(
    tab: &Tab,
    window: &FootprintConfig,
    visit: impl FnOnce(&[OrderflowPaneEntry<'_>]),
) {
    let panes: Vec<(PaneSideDto, OrderflowPaneRead<'_>)> = tab
        .panes()
        .map(|(pane, side)| (pane_side_dto(side), OrderflowPaneRead { tab, pane, window }))
        .collect();
    let entries: Vec<OrderflowPaneEntry<'_>> = panes
        .iter()
        .map(|(side, pane)| OrderflowPaneEntry { side: *side, pane })
        .collect();
    visit(&entries);
}
