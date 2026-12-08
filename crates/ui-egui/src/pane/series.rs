//! The window's side of the pane's series: the order-flow view hearing what
//! the headless core (`quantick_session::pane_core`) decides, and the reset
//! that drops the framing the draw measured with the bars.

use crate::orderflow_view::OrderflowView;
use crate::price_view::PriceView;

use super::ChartPane;
use quantick_session::pane_core::PaneFlow;
use rust_decimal::Decimal;

// `PaneCore` names this view as its flow, so it carries the core's door.
impl PaneFlow for OrderflowView {
    fn record_trade(&mut self, trade: &quantick_engine::Trade) {
        PaneFlow::record_trade(&mut **self, trade);
    }
    fn observe_tape_price_grid(&mut self, step: Decimal, reference: Option<Decimal>) {
        PaneFlow::observe_tape_price_grid(&mut **self, step, reference);
    }
    fn reset_flow_executions(&mut self) {
        PaneFlow::reset_flow_executions(&mut **self);
    }
}

impl ChartPane {
    /// The core's reset, and the framing the draw measured with it.
    pub fn reset_series(&mut self) {
        self.reset_series_with(false);
    }

    /// Reset the tape while optionally retaining deal-counter readings for a
    /// rebuild of the same market.
    pub fn reset_series_with(&mut self, keep_readings: bool) {
        self.core.reset_series_with(keep_readings);
        // Framing dies with the series; orientation is the trader's standing
        // choice about the view, not about these bars — it survives the way
        // the drawings do.
        let inverted = self.price_view.is_inverted();
        self.price_view = PriceView::new();
        self.price_view.set_inverted(inverted);
        self.frame.auto_range = None;
        self.hover_pos = None;
    }
}
