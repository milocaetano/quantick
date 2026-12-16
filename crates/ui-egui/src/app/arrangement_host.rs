//! The window's tabs in the workspace arrangement, and the chart pane read by
//! the record policy (`quantick_ui_model::tab_record`).
use crate::orderflow_view::OrderflowView;
use crate::pane::ChartPane;
use crate::shell::Tab;
use quantick_session::pane_layers::PaneLayerRead;
use quantick_session::series::PaneSeries;
use quantick_ui_model::tab_record::PaneRecordRead;
use quantick_workspace::arrangement::Arrangement;
use quantick_workspace::layout_document::LayoutId;

/// Sole physical tab order and runtime effects for the window's tabs.
pub(crate) type ArrangementHost = Arrangement<Tab>;

impl PaneRecordRead for ChartPane {
    type Flow = OrderflowView;
    fn series(&self) -> &PaneSeries {
        &self.series
    }
    fn layout_id(&self) -> Option<LayoutId> {
        self.core.layout_id()
    }
    fn legend_collapsed(&self) -> bool {
        self.legend_collapsed
    }
    fn layer_read(&self) -> PaneLayerRead<'_, OrderflowView> {
        self.core.layer_read()
    }
    fn price_view(&self) -> &quantick_chart::price_view::PriceView {
        &self.price_view
    }
}
