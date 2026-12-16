//! The pane's trait doors below the control plane: the layer policy's config
//! door and the series' [`PaneFlow`]. The control plane's doors on the same
//! pane are control-handlers' `flow_pane_doors`. Each body reads or writes the
//! pane directly.
use quantick_backpressure::progress::ProgressSnapshot;
use quantick_backpressure::worker::WorkerThreads;
use quantick_engine::Trade;
use quantick_orderflow::{ConfigDoor, HeatmapConfig};
use rust_decimal::Decimal;

use super::OrderflowPane;
use crate::pane_core::PaneFlow;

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
