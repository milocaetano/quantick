//! The app's tab runtime docked into the workspace arrangement, and the
//! tab and pane read by the record policy (`quantick_ui_model::tab_record`).
use crate::layouts::LayoutId;
use crate::orderflow_view::OrderflowView;
use crate::pane::{ChartPane, PaneSide};
use crate::tab::Tab;
use quantick_session::series::PaneSeries;
use quantick_ui_model::pane_layers::PaneLayerRead;
use quantick_ui_model::tab_record::{PaneRecordRead, TabRecordRead};
use quantick_workspace::arrangement::{Arrangement, TabRuntime};
use quantick_workspace::arrangement_document::{DeclaredLayout, SavedPaneStyle};
use quantick_workspace::{canvas::CanvasState, orderflow_panel::OrderFlowPanel};

impl TabRuntime for Tab {
    fn feed(&self) -> &str {
        &self.core.feed_id
    }
    fn symbol(&self) -> &str {
        &self.core.symbol
    }
    fn close(&mut self) {
        Tab::close(self);
    }
}

/// Sole physical tab order and runtime effects for the window's tabs.
pub(crate) type ArrangementHost = Arrangement<Tab>;

impl TabRecordRead for Tab {
    type Pane = ChartPane;
    fn flow_pane(&self) -> &ChartPane {
        &self.flow_pane
    }
    fn context_panes(&self) -> &[ChartPane] {
        &self.time_panes
    }
    fn declared_layout(&self) -> DeclaredLayout {
        self.canvas.layout.into()
    }
    fn canvas_state(&self) -> &CanvasState {
        &self.canvas.state
    }
    fn split_fraction(&self) -> f32 {
        self.canvas.split_fraction
    }
    fn context_height_shares(&self) -> Vec<f32> {
        self.canvas.context_height_shares()
    }
    fn context_collapsed_slots(&self) -> Vec<bool> {
        self.canvas.context_collapsed_slots()
    }
    fn focused_side(&self) -> PaneSide {
        Tab::focused_side(self)
    }
    fn candle_styles(&self) -> Vec<SavedPaneStyle> {
        Tab::candle_styles(self)
    }
    fn orderflow_panel(&self) -> &OrderFlowPanel {
        &self.tape().settings_panel
    }
    fn feed_link(&self) -> (bool, bool) {
        (
            self.link.replay.is_some(),
            self.link.latest_trade_ms.is_some(),
        )
    }
}

impl PaneRecordRead for ChartPane {
    type Flow = OrderflowView;
    fn series(&self) -> &PaneSeries {
        &self.series
    }
    fn layout_id(&self) -> Option<LayoutId> {
        ChartPane::layout_id(self)
    }
    fn legend_collapsed(&self) -> bool {
        self.legend_collapsed
    }
    fn layer_read(&self) -> PaneLayerRead<'_, OrderflowView> {
        ChartPane::layer_read(self)
    }
    fn price_view(&self) -> &quantick_chart::price_view::PriceView {
        &self.price_view
    }
}
