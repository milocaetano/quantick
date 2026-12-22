//! The pane's trait doors below the control plane: the layer policy's config
//! door and the series' [`PaneFlow`]. The control plane's doors on the same
//! pane are control-handlers' `flow_pane_doors`. Beside them, what a pane's
//! core answers only with its tape in hand. Each body reads or writes the
//! pane directly.
use quantick_backpressure::progress::ProgressSnapshot;
use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::price_view::LiveFrame;
use quantick_engine::Trade;
use quantick_orderflow::tape_view::TapeEnd;
use quantick_orderflow::{ConfigDoor, HeatmapConfig, LaneWindow};
use rust_decimal::Decimal;
use std::hash::{Hash as _, Hasher as _};

use super::OrderflowPane;
use crate::pane_core::{PaneCore, PaneFlow, PaneHand};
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

    /// Take what the trader's hand does on the pane, before anything reads
    /// the view this frame: the live edge stands still under it. Answers
    /// whether the edge is on its way back to the newest bar.
    pub fn take_hand(&mut self, mut hand: PaneHand) -> bool {
        hand.held |= self.layout_facts().gesture_in_flight;
        hand.busy |= hand.held;
        let seam = self.seam_slot();
        let first = self.closed_bar(seam).map(|bar| bar.open_time);
        let bars = (self.slots() - seam, first);
        // Another first bar is another series or its history, not the market.
        let same = first == self.hand_bars.1;
        let opened = bars.0.saturating_sub(self.hand_bars.0) * usize::from(same);
        let dt = (hand.now - self.hand.now).clamp(0.0, 0.05) as f32;
        (self.hand, self.hand_bars) = (hand, bars);
        (self.model.viewport).hold_live_edge(opened, hand.held, dt)
    }

    /// What this frame tells `PriceView::follow`, on a plot `height` tall.
    pub fn live_frame(&self, centre: bool, height: f32) -> LiveFrame {
        let mut view = std::hash::DefaultHasher::new();
        let history = self.seam_slot();
        let shown = self.shown_viewport();
        // Counted from the pane's own first bar: history that comes before it
        // moves no view.
        let edge = (!shown.follows_live()).then(|| shown.right_edge_bar(self.slots()));
        let edge = edge.map(|edge| (edge - history as f32).to_bits());
        (shown.px_per_bar().to_bits(), edge).hash(&mut view);
        if let Some(flow) = &self.orderflow {
            let window = match flow.live_lane_window() {
                LaneWindow::Auto { zoom } => (None, zoom.to_bits()),
                LaneWindow::Fixed { ms } => (Some(ms), 0),
            };
            (flow.tape_end().past_ms(), window).hash(&mut view);
        }
        LiveFrame {
            centre,
            live: self.shows_live(),
            busy: self.hand.busy,
            now: self.hand.now,
            height,
            view: view.finish(),
            bars: self.slots(),
            history,
        }
    }
}

impl<T: WorkerThreads, F> PaneCore<T, F>
where
    F: PaneFlow + std::ops::DerefMut<Target = OrderflowPane<T>>,
{
    /// Move the pane's own view as the trader's gesture asks: the candles'
    /// time, the price axis, the tape's window and time, an indicator's scale.
    #[expect(clippy::unreachable, reason = "only gesture intents arrive here")]
    pub fn navigate(&mut self, intent: quantick_chart_interaction::pane::Intent) {
        use quantick_chart::indicator_session::SlotId;
        use quantick_chart_interaction::pane::{Effect, update};
        use quantick_chart_interaction::pane_axis::ScaleTarget;
        for effect in update(&mut self.model, intent) {
            match effect {
                Effect::PanPrice {
                    delta_px,
                    height,
                    auto,
                    price,
                } => self.price_view.pan_drag(delta_px, height, auto, price),
                Effect::PanTape { delta_px, span_px } => {
                    if let Some(tape) = self.orderflow.as_mut() {
                        tape.pan_tape(delta_px, span_px);
                    }
                }
                Effect::ZoomTape(factor) => {
                    if let Some(tape) = self.orderflow.as_mut() {
                        tape.zoom_live_lane(factor);
                    }
                }
                Effect::TapeLive => {
                    if let Some(tape) = self.orderflow.as_mut() {
                        tape.set_tape_end(TapeEnd::Live);
                    }
                }
                Effect::Scale {
                    target: ScaleTarget::Price,
                    action,
                } => self.price_view.apply_scale(action),
                Effect::Scale {
                    target: ScaleTarget::Indicator(slot),
                    action,
                } => {
                    if let Some(view) = self.indicators.view_mut(SlotId(slot)) {
                        view.scale.apply_scale(action);
                    }
                }
                Effect::ResizeTape { delta, width } => {
                    if let Some(tape) = self.orderflow.as_mut() {
                        tape.resize_live_lane(delta, width);
                    }
                }
                Effect::IndicatorSizing { slot, sizing } => {
                    if let Some(view) = self.indicators.view_mut(SlotId(slot)) {
                        view.sizing = sizing.into();
                    }
                }
                Effect::Menu(_) => unreachable!("only gesture intents arrive here"),
            }
        }
    }
}
