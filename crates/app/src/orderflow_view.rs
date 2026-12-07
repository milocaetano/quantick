//! egui facade for the asynchronous order-flow heatmap.
//!
//! The state and every door are [`OrderflowPane`]'s, the headless core this
//! view derefs to; the book itself lives on the worker
//! [`crate::orderflow_worker::spawn`] starts on this window's threads. This
//! layer keeps the egui passes: it paints the latest already-built frame, so a
//! dense book never blocks the UI, draws the settings tabs and resolves the
//! cursor's heat cell.

use eframe::egui;
pub(crate) use quantick_orderflow::FlowCellHit;
use quantick_orderflow::book_worker::BookWorker;
use quantick_orderflow::{BubbleScaleTarget, HeatmapConfig, LaneView, LaneWindow};
use quantick_ui_model::orderflow_pane::OrderflowPane;
pub(crate) use quantick_ui_model::orderflow_pane::{LiveLane, VisibleBarTimeline};
#[cfg(test)]
use quantick_ui_model::pane_menu_apply::PaneMenuFlow as _;
use rust_decimal::Decimal;

use crate::bubble_presets;
use crate::viewport::Viewport;
use crate::worker_progress::OsThreads;
use quantick_chart::flow_scene::cell_hit::{CellProbe, flow_cell_at};

// What the controller tests below name through `use super::*`.
#[cfg(test)]
use {
    quantick_chart::state::ChartState,
    quantick_engine::{Bar, Trade},
    quantick_feed::DepthEvent,
    quantick_orderflow::engine::CaptureStatus,
    quantick_stores::bubble_look::{BubbleLook, LoadedPresets},
};

#[cfg(test)]
#[path = "orderflow_view/tests/asset_look_tests.rs"]
mod asset_look_tests;
mod constants;
#[cfg(test)]
#[path = "orderflow_view/flow_execution/tests/view.rs"]
mod flow_execution_tests;
mod frame;
pub(crate) mod layers;
#[cfg(test)]
#[path = "orderflow_view/tests/native_split_tests.rs"]
mod native_split_tests;
#[cfg(test)]
#[path = "orderflow_view/tests/pending_tests.rs"]
mod pending_tests;
mod settings;
#[cfg(test)]
#[path = "orderflow_view/tests/tape_frame_tests.rs"]
mod tape_frame_tests;

/// The order-flow pane on this window's threads, with its egui passes.
pub struct OrderflowView(OrderflowPane<OsThreads>);

impl std::ops::Deref for OrderflowView {
    type Target = OrderflowPane<OsThreads>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for OrderflowView {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl OrderflowView {
    /// A view for `symbol` on a book worker of its own, opening on the
    /// launch root's presets file.
    #[must_use]
    pub fn new(symbol: impl Into<String>) -> Self {
        let symbol = symbol.into();
        Self::on_worker(&symbol, crate::orderflow_worker::spawn(&symbol))
    }

    fn on_worker(symbol: &str, worker: BookWorker) -> Self {
        Self(OrderflowPane::new(symbol, worker, bubble_presets::load()))
    }

    /// Resolve the topmost displayed L2 heat cell under `position` from the frame the chart
    /// most recently painted, the candles ending at `history_right` and the tape right of them
    /// and of the strip, as painted. Projection and hit testing share [`Self::projected`]; the
    /// lookup is O(visible cells), only for a cursor snapshot.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn control_flow_cell_at(
        &self,
        chart_rect: egui::Rect,
        viewport: &Viewport,
        total_bars: usize,
        history_right: f32,
        inverted: bool,
        position: egui::Pos2,
    ) -> Option<FlowCellHit> {
        let frame = &**self.drawn_frame()?;
        let lane_px = (chart_rect.right() - history_right - self.trail_strip_px).max(0.0);
        let layout = self.projected((chart_rect, viewport, total_bars), frame, lane_px);
        let probe = CellProbe {
            layout: layout.with_inverted(inverted),
            position: (position.x, position.y),
        };
        flow_cell_at(probe, self.cached_config(), frame, || {
            self.held_heat(frame)
                .map(|heat| (heat, self.tape_end().past_ms()))
        })
    }

    // The pane's drawing names these by path, which never derefs.

    pub(crate) fn tape_price_range(&self) -> Option<(f64, f64)> {
        self.0.tape_price_range()
    }
    #[must_use]
    pub fn depth_visible(&self) -> bool {
        self.0.depth_visible()
    }
    pub fn capture_grouping_now(&mut self) -> Decimal {
        self.0.capture_grouping_now()
    }
}

// The pane's generic owners name this view as their flow type, so it carries
// the core's doors.

impl quantick_orderflow::ConfigDoor for OrderflowView {
    fn config(&self) -> &HeatmapConfig {
        quantick_orderflow::ConfigDoor::config(&self.0)
    }
    fn edit_config(&mut self, edit: &mut dyn FnMut(&mut HeatmapConfig)) -> bool {
        quantick_orderflow::ConfigDoor::edit_config(&mut self.0, edit)
    }
}

impl quantick_ui_model::pane_menu_apply::PaneMenuFlow for OrderflowView {
    fn flow_execution_active(&self) -> bool {
        self.0.flow_execution_active()
    }
    fn ignore_flow_opening(&self) -> bool {
        self.0.ignore_flow_opening()
    }
    fn set_ignore_flow_opening(&mut self, ignore: bool) -> bool {
        self.0.set_ignore_flow_opening(ignore)
    }
    fn live_lane_window(&self) -> LaneWindow {
        self.0.live_lane_window()
    }
    fn lane_window_setting(&self) -> LaneWindow {
        self.0.lane_window_setting()
    }
    fn set_live_lane_window(&mut self, window: LaneWindow) {
        self.0.set_live_lane_window(window);
    }
    fn set_lane_view(&mut self, view: LaneView) -> bool {
        self.0.set_lane_view(view)
    }
    fn set_bubble_display_scale(&mut self, target: BubbleScaleTarget, value: f32) -> bool {
        self.0.set_bubble_display_scale(target, value)
    }
    fn settings_panel_mut(&mut self) -> &mut quantick_workspace::orderflow_panel::OrderFlowPanel {
        self.0.settings_panel_mut()
    }
}

#[cfg(test)]
impl OrderflowView {
    pub(crate) fn with_worker_for_test(symbol: &str, worker: BookWorker) -> Self {
        Self::on_worker(symbol, worker)
    }

    pub(crate) fn base_capture_grouping_for_test(&mut self) -> Decimal {
        self.0.base_capture_grouping_for_test()
    }
}

#[cfg(test)]
mod tests;
