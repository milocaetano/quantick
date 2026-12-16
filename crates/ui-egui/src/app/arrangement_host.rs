//! The window's tabs in the workspace arrangement, and the chart pane read by
//! the record policy (`quantick_ui_model::tab_record`).
use crate::layouts::LayoutId;
use crate::orderflow_view::OrderflowView;
use crate::pane::ChartPane;
use crate::shell::Tab;
use quantick_session::pane_layers::PaneLayerRead;
use quantick_session::series::PaneSeries;
use quantick_ui_model::pane_menu_apply::PaneMenuWrite;
use quantick_ui_model::tab_recipe::PaneRecordWrite;
use quantick_ui_model::tab_record::PaneRecordRead;
use quantick_workspace::arrangement::Arrangement;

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

impl PaneRecordWrite for ChartPane {
    fn menu_write(&mut self) -> PaneMenuWrite<'_, OrderflowView> {
        PaneMenuWrite {
            layer: quantick_session::pane_layers::PaneLayerWrite {
                pane: self.core.id,
                layers: &mut self.core.layers,
                orderflow: self.core.orderflow.as_mut(),
                state: &self.core.series.state,
                presentation: &mut self.core.presentation,
                drawings: &mut self.core.drawings,
            },
            model: &mut self.core.model,
            gestures: &mut self.core.gestures,
            price_view: &mut self.core.price_view,
            series: self.core.series.read(&self.core.spec),
            drawings_key: self.core.layout.drawings_key.as_ref(),
        }
    }
}
