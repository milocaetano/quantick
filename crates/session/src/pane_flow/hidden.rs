//! The picture a hidden pane keeps ready, so the first frame that shows the
//! pane already has heat: its worker is told now and then what the pane would
//! show, and builds it at the pace of a pane nobody looks at.

use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::flow_geometry::{FlowRect, FlowWindow, FlowWindowInputs};
use quantick_chart::pane_split::fit_width;
use quantick_chart::price_axis_fit::{PriceAxisFit, window_slices};
use quantick_orderflow::book_worker::BookCommand;
use quantick_orderflow::projection::TapeHorizontalGeometry;
use quantick_orderflow::reserved_span_ms;

use super::{OrderflowPane, VisibleBarTimeline};
use crate::pane_core::{PaneCore, PaneFlow};
use crate::pane_layers::FlowLayers;

impl<T: WorkerThreads, F> PaneCore<T, F>
where
    F: PaneFlow + FlowLayers + std::ops::DerefMut<Target = OrderflowPane<T>>,
{
    /// Have the picture this hidden pane would show on a chart of `size`
    /// built, at most every few seconds; `auto_range` is the price fit of its
    /// last draw. The first frame drawn moves it onto its own axis, so the
    /// size may be another pane's for a pane never drawn.
    pub fn prepare_hidden(&mut self, size: (f32, f32), auto_range: Option<(f64, f64)>) {
        let demand = self.layer_read().projection_demand();
        let (view, total) = (self.shown_viewport(), self.slots());
        let (tape_only, native_tape) = self.tape_modes();
        let price_view = *self.price_view_of(self.axis_side());
        let (state, prefix) = (&self.series.state, self.series.history_prefix.as_slice());
        let series = (prefix, state.bars(), state.partial());
        let Some(flow) = self.orderflow.as_mut().filter(|_| total > 0) else {
            return;
        };
        flow.set_projection_demand(demand);
        let (width, height) = size;
        let lane_width_px = flow.live_lane(width).map_or(0.0, |lane| lane.width_px);
        // A pane drawn before keeps the candles' width it had.
        let candles_px = match self.model.candles_px {
            drawn if drawn > 0.0 => drawn,
            _ => (width - lane_width_px).max(0.0),
        };
        let (start, end) = view.visible_range(candles_px, total);
        let fit = view.visible_range(fit_width(tape_only, width, 0.0, candles_px), total);
        let (before, closed, partial) = window_slices(series, fit);
        let tape_padding_px =
            TapeHorizontalGeometry::native_price_inset_px(flow.cached_config(), width, height);
        let fitted = PriceAxisFit {
            native_tape,
            tape_range: flow.tape_price_range(),
            previous_auto: auto_range,
            bounds: (0.0, height),
            tape_padding_px,
        }
        .resolve(
            before.iter().chain(closed),
            partial,
            series.2.or(series.1.last()),
        );
        let Some((fitted, _)) = fitted else { return };
        let rect = |right| FlowRect {
            left: 0.0,
            top: 0.0,
            right,
            bottom: height,
        };
        let window = FlowWindow::new(FlowWindowInputs {
            viewport: &view,
            total,
            prefix_len: prefix.len(),
            start,
            end,
            closed_total: prefix.len() + series.1.len(),
            chart: rect(width),
            history: rect(candles_px),
            lane_width_px,
        });
        let timeline = VisibleBarTimeline::of_window(state.timeline_revision(), &window, series);
        let window_ms = flow.live_lane_window_ms(series.1);
        let mut request = flow.request(
            timeline,
            (
                window.lane,
                window.on_newest_bar,
                Some(reserved_span_ms(series.1)),
            ),
            price_view.scale(fitted, 0.0, height).range(),
            Some(window.pane_geometry(series.1, series.2, window_ms)),
        );
        // Its clock stopped when it was last on screen.
        request.lane_now_ms = None;
        let sides = flow.for_sides(request);
        flow.worker.send(BookCommand::Prepare(sides));
    }
}
