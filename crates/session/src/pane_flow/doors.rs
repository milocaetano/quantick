//! The pane's trait doors below the control plane: the layer policy's config
//! door and the series' [`PaneFlow`]. The control plane's doors on the same
//! pane are control-handlers' `flow_pane_doors`. Beside them, what a pane's
//! core answers only with its tape in hand. Each body reads or writes the
//! pane directly.
use quantick_backpressure::progress::ProgressSnapshot;
use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::price_view::LiveFrame;
use quantick_engine::Trade;
use quantick_orderflow::{ConfigDoor, HeatmapConfig};
use rust_decimal::Decimal;

use super::OrderflowPane;
use crate::pane_core::{PaneCore, PaneFlow};
use crate::pane_layers::FlowLayers;

impl<T: WorkerThreads> ConfigDoor for OrderflowPane<T> {
    fn config(&self) -> &HeatmapConfig {
        &self.config
    }
    fn edit_config(&mut self, edit: &mut dyn FnMut(&mut HeatmapConfig)) -> bool {
        Self::edit_config(self, edit)
    }
}

impl<T: WorkerThreads> PaneFlow for OrderflowPane<T> {
    fn record_trade(&mut self, trade: &Trade) {
        Self::record_trade(self, trade);
    }
    fn record_history(&mut self, trades: &[Trade]) {
        Self::record_history(self, trades);
    }
    fn observe_tape_price_grid(&mut self, step: Decimal, reference: Option<Decimal>) {
        Self::observe_tape_price_grid(self, step, reference);
    }
    fn reset_flow_executions(&mut self) {
        Self::reset_flow_executions(self);
    }
    fn worker_progress(&self) -> Option<ProgressSnapshot> {
        Some(OrderflowPane::worker_progress(self))
    }
}

impl<T: WorkerThreads, F> PaneCore<T, F>
where
    F: PaneFlow + FlowLayers + std::ops::Deref<Target = OrderflowPane<T>>,
{
    /// Whether the pane shows live: the newest bar in the candles' window and
    /// the tape, if any, at now. `false` while either is held in the past.
    pub fn shows_live(&self) -> bool {
        self.shown_viewport().shows_newest(self.slots())
            && (self.orderflow.as_ref()).is_none_or(|flow| flow.tape_end().is_live())
    }

    /// What this frame tells `PriceView::follow` about the live edge.
    pub fn live_frame(&self, centre: bool, held: bool, dt: f32) -> LiveFrame {
        LiveFrame {
            centre,
            live: self.shows_live(),
            held,
            dt,
        }
    }
}
