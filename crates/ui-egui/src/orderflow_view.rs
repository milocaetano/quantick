//! egui facade for the asynchronous order-flow heatmap.
//!
//! The state and every door are [`OrderflowPane`]'s, the headless core this
//! view derefs to; the book itself lives on the worker
//! [`quantick_shell_runtime::orderflow_worker::spawn`] starts on this window's
//! threads. This layer keeps the egui passes: it paints the latest
//! already-built frame, so a dense book never blocks the UI, draws the
//! settings tabs and resolves the cursor's heat cell.

use quantick_chart::geometry::PixelRect;
pub(crate) use quantick_orderflow::FlowCellHit;
use quantick_orderflow::HeatmapConfig;
use quantick_orderflow::book_worker::BookWorker;
use quantick_session::pane_flow::OrderflowPane;
pub(crate) use quantick_session::pane_flow::{LiveLane, VisibleBarTimeline};
use quantick_shell_runtime::operator_home::operator_paths;
use rust_decimal::Decimal;

use crate::scene_painter::EguiRect;
use crate::viewport::Viewport;
use quantick_chart::flow_scene::cell_hit::{CellProbe, flow_cell_at};
use quantick_feed::worker_threads::OsThreads;
use quantick_stores::bubble_presets;

// What the controller tests below name through `use super::*`.
#[cfg(test)]
use {
    quantick_chart::state::ChartState,
    quantick_engine::{Bar, Trade},
    quantick_orderbook::DepthEvent,
    quantick_orderflow::LaneWindow,
    quantick_stores::bubble_look::BubbleLook,
};

#[cfg(test)]
#[path = "orderflow_view/tests/asset_look_tests.rs"]
mod asset_look_tests;
#[cfg(test)]
#[path = "orderflow_view/flow_execution/tests/view.rs"]
mod flow_execution_tests;
mod frame;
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
        Self::on_worker(
            &symbol,
            quantick_shell_runtime::orderflow_worker::spawn(&symbol),
        )
    }

    fn on_worker(symbol: &str, worker: BookWorker) -> Self {
        Self(OrderflowPane::new(
            symbol,
            worker,
            bubble_presets::load_operator(operator_paths().bubbles.as_deref()),
        ))
    }

    /// Resolve the topmost displayed L2 heat cell under `position` from the frame the chart
    /// most recently painted there, the candles ending at `history_right` and the tape right of them
    /// and of the strip, as painted. Projection and hit testing share [`Self::projected`]; the
    /// lookup is O(visible cells), only for a cursor snapshot.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn control_flow_cell_at(
        &self,
        chart_rect: PixelRect,
        viewport: &Viewport,
        total_bars: usize,
        history_right: f32,
        inverted: bool,
        position: quantick_drawings::Px,
    ) -> Option<FlowCellHit> {
        let lane_px = (chart_rect.right - history_right - self.trail_strip_px).max(0.0);
        let frame = &**self.drawn_frame_at(position.x, chart_rect.right - lane_px)?;
        let layout = self.projected((chart_rect.egui(), viewport, total_bars), frame, lane_px);
        let probe = CellProbe {
            layout: layout.with_inverted(inverted),
            position: (position.x, position.y),
            axis: self.painted_axis(),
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

// `PaneCore` names this view as its flow; it hears what the pane it wraps hears.
impl quantick_session::pane_core::FlowWrapper for OrderflowView {}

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
