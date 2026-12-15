//! The window's side of the pane's series: the order-flow view hearing what
//! the headless core (`quantick_session::pane_core`) decides.

use crate::orderflow_view::OrderflowView;

use quantick_session::pane_core::PaneFlow;
use rust_decimal::Decimal;

// `PaneCore` names this view as its flow, so it carries the core's door.
impl PaneFlow for OrderflowView {
    fn record_trade(&mut self, trade: &quantick_engine::Trade) {
        PaneFlow::record_trade(&mut **self, trade);
    }
    fn record_history(&mut self, trades: &[quantick_engine::Trade]) {
        PaneFlow::record_history(&mut **self, trades);
    }
    fn observe_tape_price_grid(&mut self, step: Decimal, reference: Option<Decimal>) {
        PaneFlow::observe_tape_price_grid(&mut **self, step, reference);
    }
    fn reset_flow_executions(&mut self) {
        PaneFlow::reset_flow_executions(&mut **self);
    }
}
