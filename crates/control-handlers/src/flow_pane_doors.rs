//! The pane's trait doors: the layer policy's config door, the series'
//! [`PaneFlow`], the bubble calls'
//! look and asset save, the order-flow scopes' engine read and the axis
//! gestures' native tape. Each body reads or writes the pane directly.
use quantick_appearance::orderflow::OrderflowAppearance as Theme;
use quantick_backpressure::worker::WorkerThreads;
use quantick_control_handlers::axis_pane::NativeTape;
use quantick_control_handlers::bubble_pane::{AssetSave, BubbleLook};
use quantick_control_handlers::orderflow::{
    BubblesStateSnapshot, FlowExecutionSnapshot, OrderflowEngine,
};
use quantick_control_handlers::owner_fault::OwnerFault;
use quantick_control_handlers::wire::bubble_preset::{ListInput, ListResult, page};
use quantick_control_handlers::wire::tape_view::TapeViewSnapshot;
use quantick_engine::Trade;
use quantick_orderflow::engine::{BookLadder, CaptureStatus, OrderflowHealth};
use quantick_orderflow::projection::GapPrimitive;
use quantick_orderflow::tape_view::TapeEnd;
use quantick_orderflow::{ConfigDoor, HeatmapConfig, LaneWindow, TickTuning};
use quantick_session::pane_core::PaneFlow;
use quantick_stores::bubble_asset_store::SaveSwitch;
use rust_decimal::Decimal;

use super::OrderflowPane;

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
    fn observe_tape_price_grid(&mut self, step: Decimal, reference: Option<Decimal>) {
        Self::observe_tape_price_grid(self, step, reference);
    }
    fn reset_flow_executions(&mut self) {
        Self::reset_flow_executions(self);
    }
}

impl<T: WorkerThreads> BubbleLook<Theme> for OrderflowPane<T> {
    fn wear_preset(
        &mut self,
        name: &str,
        spheres: bool,
        theme: &Theme,
    ) -> Result<bool, OwnerFault> {
        (self.apply_named_preset_with(name, spheres, theme))
            .map_err(|error| OwnerFault::new(error.to_string()))
    }
    fn restore_factory_look(&mut self) -> bool {
        self.reset_bubble_look()
    }
    fn presets_page(&self, input: &ListInput) -> Result<ListResult, OwnerFault> {
        page(input, &self.look).map_err(|error| OwnerFault::new(error.to_string()))
    }
    fn wear_tick(&mut self, preset: Option<&str>, tuning: TickTuning) -> Result<bool, OwnerFault> {
        self.apply_tick_preset(preset, tuning)
            .map_err(|error| OwnerFault::new(error.to_string()))
    }
    fn look_snapshot(&self) -> BubblesStateSnapshot {
        self.bubbles_snapshot()
    }
    fn look_config(&self) -> &HeatmapConfig {
        &self.config
    }
}

impl<T: WorkerThreads> AssetSave for OrderflowPane<T> {
    fn asset_key(&self) -> Option<&str> {
        self.look.asset().map(|asset| asset.key())
    }
    fn switch_asset_save(&mut self, on: bool) -> Option<SaveSwitch> {
        self.look.set_save_changes(on)
    }
}

impl<T: WorkerThreads> OrderflowEngine for OrderflowPane<T> {
    fn config(&self) -> &HeatmapConfig {
        &self.config
    }
    /// The book frame the last application frame published, under the
    /// `cached_*` no-sync contract. The ladder is `None` while capture is off
    /// or the book has no snapshot yet: an honest absence, never an empty book.
    fn book(
        &self,
    ) -> (
        &CaptureStatus,
        Option<&BookLadder>,
        Decimal,
        &[GapPrimitive],
    ) {
        (
            &self.published.status,
            self.published.ladder.as_deref(),
            self.published.base_price_grouping,
            self.drawn_frame()
                .map_or(&[], |frame| frame.projection.gaps.as_slice()),
        )
    }
    fn health(&self) -> &OrderflowHealth {
        &self.published.health
    }
    fn live_end_ms(&self) -> Option<i64> {
        self.cached_live_end_ms()
    }
    fn book_held_at_ms(&self) -> Option<i64> {
        Self::book_held_at_ms(self)
    }
    fn bubbles(&self) -> BubblesStateSnapshot {
        self.bubbles_snapshot()
    }
    fn flow_execution(&self) -> Option<FlowExecutionSnapshot> {
        self.flow_execution_snapshot_frame()
            .map(|frame| (frame.as_ref(), self.flow_execution_progress()).into())
    }
}

impl<T: WorkerThreads> NativeTape for OrderflowPane<T> {
    fn move_tape_window(&mut self, window: LaneWindow, file: bool) {
        self.move_live_lane_window(window, file);
    }
    fn move_tape_end(&mut self, end: TapeEnd) {
        self.set_tape_end(end);
    }
    fn tape_frame(&self) -> Option<TapeViewSnapshot> {
        self.tape_view_snapshot()
    }
}
