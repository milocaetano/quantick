//! The control plane's trait doors on session's order-flow pane: the bubble
//! calls' look and asset save, the order-flow scopes' engine read and the
//! axis gestures' native tape. Each body reads or writes the pane through its
//! own calls; the pane's doors below the control plane are session's.
use quantick_appearance::orderflow::OrderflowAppearance as Theme;
use quantick_backpressure::worker::WorkerThreads;
use quantick_orderflow::engine::{BookLadder, CaptureStatus, OrderflowHealth};
use quantick_orderflow::projection::GapPrimitive;
use quantick_orderflow::tape_view::TapeEnd;
use quantick_orderflow::{HeatmapConfig, LaneWindow, TickTuning};
use quantick_session::pane_flow::OrderflowPane;
use quantick_stores::bubble_asset_store::SaveSwitch;
use rust_decimal::Decimal;

use crate::axis_pane::NativeTape;
use crate::bubble_pane::{AssetSave, BubbleLook};
use crate::bubble_preset::snapshot;
use crate::orderflow::{BubblesStateSnapshot, FlowExecutionSnapshot, OrderflowEngine};
use crate::owner_fault::OwnerFault;
use quantick_control_wire::bubble_preset::{ListInput, ListResult, page};
use quantick_control_wire::tape_view::TapeViewSnapshot;

/// Snapshot only published tape state; capturing never wakes the worker.
fn bubbles<T: WorkerThreads>(pane: &OrderflowPane<T>) -> BubblesStateSnapshot {
    snapshot(
        pane.cached_config(),
        pane.published().health.floored_quantity,
        pane.dot_scale(),
        &pane.recorded_opening_bursts(),
        pane.look(),
    )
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
        page(input, self.look()).map_err(|error| OwnerFault::new(error.to_string()))
    }
    fn wear_tick(&mut self, preset: Option<&str>, tuning: TickTuning) -> Result<bool, OwnerFault> {
        self.apply_tick_preset(preset, tuning)
            .map_err(|error| OwnerFault::new(error.to_string()))
    }
    fn look_snapshot(&self) -> BubblesStateSnapshot {
        bubbles(self)
    }
    fn look_config(&self) -> &HeatmapConfig {
        self.cached_config()
    }
}

impl<T: WorkerThreads> AssetSave for OrderflowPane<T> {
    fn asset_key(&self) -> Option<&str> {
        self.asset().map(|asset| asset.key())
    }
    fn switch_asset_save(&mut self, on: bool) -> Option<SaveSwitch> {
        self.set_save_asset_changes(on)
    }
}

impl<T: WorkerThreads> OrderflowEngine for OrderflowPane<T> {
    fn config(&self) -> &HeatmapConfig {
        self.cached_config()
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
        let published = self.published();
        (
            &published.status,
            published.ladder.as_deref(),
            published.base_price_grouping,
            self.drawn_frame()
                .map_or(&[], |frame| frame.projection.gaps.as_slice()),
        )
    }
    fn health(&self) -> &OrderflowHealth {
        &self.published().health
    }
    fn live_end_ms(&self) -> Option<i64> {
        self.cached_live_end_ms()
    }
    fn book_held_at_ms(&self) -> Option<i64> {
        Self::book_held_at_ms(self)
    }
    fn bubbles(&self) -> BubblesStateSnapshot {
        bubbles(self)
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
        let ((window_ms, retained), window) =
            (self.tape_bounds(), self.cached_config().live_lane.window);
        let snapshot = TapeViewSnapshot::new(self.tape_end(), window, window_ms, retained);
        self.cached_config().native_tape().then_some(snapshot)
    }
}

#[cfg(test)]
#[path = "flow_pane_doors_tests.rs"]
mod tests;
