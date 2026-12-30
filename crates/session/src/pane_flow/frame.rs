//! The pane's per-frame reads: the projection request the pane sends every
//! frame, the native tape's held end and clock, the live strip's rows and
//! FLOW's execution capture. The painters that draw the answers are app's.
use std::cell::Ref;
use std::sync::Arc;

use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::flow_geometry::{FlowRect, ProjectedLayout};
use quantick_chart::flow_scene::bubbles::PaintedBubbles;
use quantick_chart::flow_scene::pane::{self, BubblePass, KeptFlow, TapeMemory};
use quantick_chart::live_strip::{HistogramRow, forming_rows};
use quantick_chart::state::ChartState;
use quantick_chart::viewport::Viewport;
use quantick_engine::BarFootprint;
use quantick_orderflow::book_worker::BookCommand;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::{
    PENDING_LANE_REFERENCE_MS, ProjectionRequest, SideRequests, VisibleOrderflow,
};
use quantick_orderflow::frame_stages::{FrameLaps, FrameStage, StageMarks, StageReading};
use quantick_orderflow::kept_screen::PaintAsk;
use quantick_orderflow::projection::flow_tape::{FlowProgress, FlowTapeFrame};
use quantick_orderflow::projection::{
    CarriedTape, HeldHeat, PaneGeometry, PastHeat, PastTape, PriceWindow,
};
use quantick_orderflow::tape_view::TapeEnd;
use quantick_orderflow::{LaneSide, LiveEdge};

use super::{OrderflowPane, VisibleBarTimeline, sides};

impl<T: WorkerThreads> OrderflowPane<T> {
    /// `frame`'s layout over the chart, the strip the pane carved left of the
    /// divider included: every painter and the cursor's lookup map through it.
    pub fn projected<'a>(
        &self,
        (chart, viewport, total_bars): (FlowRect, &'a Viewport, usize),
        frame: &VisibleOrderflow,
        lane_px: f32,
    ) -> ProjectedLayout<'a> {
        let (first, slots) = (frame.first_bar_index, frame.slot_count);
        let mut layout = ProjectedLayout::new(chart, viewport, total_bars, first, slots, lane_px);
        (layout.trail_strip_px, layout.prefix_len) = (self.trail_strip_px, self.prefix_len);
        self.sides.lay(layout)
    }

    /// Request projection of the visible bar slice for each side shown and
    /// return an already-built frame to paint. The two sides share one price
    /// range today, so one frame answers both; once their frames differ this
    /// is the trail's, and the pane keeps the tape's own beside it for
    /// [`Self::depth_layers`], [`Self::bubble_layers`] and the cursor
    /// ([`Self::drawn_frame_at`]).
    ///
    /// Never blocks: a heavy projection only delays the next frame swap, not
    /// the UI. Marks where the request and the pending tape's frame end on
    /// `marks`, and opens the pane's next frame of stage timings ([`Self::record_stages`]).
    #[allow(clippy::too_many_arguments)]
    pub fn project_visible(
        &mut self,
        timeline: VisibleBarTimeline<'_>,
        lane: bool,
        on_newest_bar: bool,
        lane_reference_ms: Option<i64>,
        price_range: (f64, f64),
        pane_geometry: Option<PaneGeometry>,
        marks: &mut dyn StageMarks,
    ) -> Option<Arc<VisibleOrderflow>> {
        self.stage_timings.get_mut().close_frame();
        self.placed.get_mut().take();
        if !self.config.any_layer_enabled() {
            self.kept.hide();
            self.outgoing = None;
            self.tape_frame = None;
            return None;
        }
        self.sync_published();
        // Zoom, retention and the live edge all move under a held end.
        self.clamp_tape_end(self.tape_end);
        self.advance_outgoing(lane);
        let edge = (lane, on_newest_bar, lane_reference_ms);
        let request = self.request(timeline, edge, price_range, pane_geometry);
        // Every frame, with no gate of its own. The worker coalesces requests
        // latest-wins and decides for itself what is worth rebuilding, so the
        // only thing a gate here could add is a bar snapshot older than the
        // prints it is supposed to place — which is how a fresh print ends up
        // outside the timeline and drawn nowhere.
        let bars = request.closed.iter().chain(&request.partial);
        let ask = PaintAsk {
            first_slot: request.first_bar_index,
            opens: bars.map(|bar| bar.open_time),
            bucket: self.published.base_price_grouping,
            axis: price_range,
        };
        let (trail, tape) = self.sides_shown(lane);
        // The two sides ask for the same thing today.
        let asked = [&request, &request];
        let [candles, own] = self.open_sides(ask, [trail, tape], sides::alike(asked));
        marks.ended(FrameStage::Request, None);
        // The candles' last, whose overlay the pane's tape remembers as drawn.
        let mut complete = |painted: Option<Arc<VisibleOrderflow>>| {
            self.complete_pending_frame(&request, painted.as_ref())
        };
        // A tape off screen keeps its frame and paints none.
        let own = own
            .filter(|_| tape)
            .and_then(|own| complete(Some(Arc::clone(&own))).or(Some(own)));
        // The tape alone paints nothing of the candles'.
        let alone = own.is_some() && !trail;
        let frame = if alone { None } else { complete(candles) };
        let on_tape = own.as_ref().or(frame.as_ref());
        let key = (
            self.tape_end.past_ms().unwrap_or(i64::MAX),
            self.tape_bounds().0,
            on_tape.map_or(0, |frame| frame.slot_count),
        );
        self.tape_motion.get_mut().open_frame(key);
        self.past_heat.get_mut().advance_frame();
        marks.ended(FrameStage::PendingTape, None);
        let sides = self.for_sides(request);
        self.worker.send(BookCommand::Project(sides));
        let live = self.tape_end.is_live();
        let on_clock = |frame: Arc<VisibleOrderflow>| {
            let edge = self.tape_edge(&frame).filter(|_| live);
            frame.on_clock(edge)
        };
        let (frame, own) = (frame.map(on_clock), own.map(on_clock));
        self.tape_frame = own;
        if alone {
            self.tape_frame.clone()
        } else {
            frame
        }
    }

    /// What the worker is asked for over `timeline`: with a `lane` or without
    /// one, whether the newest bar is in it, and the lane's automatic window.
    pub(super) fn request(
        &mut self,
        timeline: VisibleBarTimeline<'_>,
        (lane, on_newest_bar, lane_reference_ms): (bool, bool, Option<i64>),
        price_range: (f64, f64),
        pane_geometry: Option<PaneGeometry>,
    ) -> ProjectionRequest {
        ProjectionRequest {
            timeline_revision: timeline.revision,
            first_bar_index: timeline.first_bar_index,
            zoom_slots: timeline.zoom_slots,
            closed: timeline.closed_bars(),
            partial: timeline.partial.cloned(),
            lane,
            on_newest_bar,
            lane_reference_ms,
            lane_now_ms: self.lane_now_ms(),
            lane_end_cap_ms: self.pane_tape.window_cap_ms(),
            price_range,
            // The tape's level follows its own prints, never the candle axis.
            dot_zoom: pane_geometry.map(|geometry| {
                let tape_span = self.tape_price_range().map(|(low, high)| high - low);
                self.dot_rungs
                    .choose(geometry, &self.config, price_range, tape_span)
            }),
        }
    }

    /// Whether a pane with a `lane` or without one shows the trail and the
    /// tape: with none to draw it is the trail's, whatever its switches say.
    fn sides_shown(&self, lane: bool) -> (bool, bool) {
        let shown = self.config.live_lane.shown_view();
        let tape = lane && shown.shows(LaneSide::Tape);
        (!tape || shown.shows(LaneSide::Trail), tape)
    }

    /// `request` for each side shown.
    pub(super) fn for_sides(&self, request: ProjectionRequest) -> Box<SideRequests> {
        let (trail, tape) = self.sides_shown(request.lane);
        Box::new(SideRequests {
            trail: trail.then(|| request.clone()),
            tape: tape.then_some(request),
        })
    }

    /// What the pane keeps beside the frame for the depth pass: the held
    /// tape's book ([`Self::held_heat`]) and what stays on screen.
    #[must_use]
    pub fn kept_flow<'a>(&'a self, held: Option<&'a HeldHeat>) -> KeptFlow<'a> {
        KeptFlow {
            held,
            screen: &self.kept,
            depth_only_zoom: Some(&self.depth_only_zoom),
            bbo_fade: Some(&self.bbo_fade),
            now_ms: self.market_now_ms(),
            strip: Some(&self.strip_glide),
        }
    }

    /// Add one stage pass's laps to the frame [`Self::project_visible`] opened.
    pub fn record_stages(&self, laps: &FrameLaps) {
        self.stage_timings.borrow_mut().absorb(laps);
    }

    /// The pane's recent frames, stage by stage, for the health summary.
    #[must_use]
    pub fn frame_stages(&self) -> Vec<StageReading> {
        self.stage_timings.borrow().readings()
    }

    /// `painted`, the frame this paint shows, with the prints the worker has not published
    /// yet overlaid ([`quantick_orderflow::pane_tape::PaneTape::complete_frame`]).
    pub(crate) fn complete_pending_frame(
        &mut self,
        request: &ProjectionRequest,
        painted: Option<&Arc<VisibleOrderflow>>,
    ) -> Option<Arc<VisibleOrderflow>> {
        self.pane_tape
            .complete_frame(&self.config, request, painted)
    }

    /// The book beside a tape held in the past, and its shift onto the
    /// tape's clock: a drag moves it and places no band.
    pub fn held_heat(&self, frame: &VisibleOrderflow) -> Option<HeldHeat> {
        let edge = self.tape_edge(frame).filter(|_| !self.tape_end.is_live())?;
        let past = self.published.past_tape.as_ref().map(|past| &past.heat);
        let clock = (edge.now_ms, edge.window_ms, frame.slot_count);
        let grouping = frame.projection.effective_grouping;
        Some(self.past_heat.borrow_mut().place(past, clock, grouping))
    }

    /// The bubble pass over `frame` from the pane's state: the tape's
    /// memories, clock and held past, and whether FLOW replaces the history.
    pub fn bubble_pass<'a>(
        &'a self,
        frame: &'a VisibleOrderflow,
        layout: ProjectedLayout<'a>,
        style: OrderflowRenderStyle,
        (price_range, tick_chart): ((f64, f64), bool),
    ) -> BubblePass<'a> {
        let (dots, rebuilds) = self.tape_memories();
        BubblePass {
            frame,
            layout,
            style,
            price_range,
            tick_chart,
            flow_replaces_history: self.flow_execution_replaces_history(),
            dot_rungs: &self.dot_rungs,
            memory: TapeMemory { dots, rebuilds },
            native_tape: self.config.native_tape(),
            tape_live: self.tape_end.is_live(),
            past_tape: self.published.past_tape.as_deref(),
            screen: &self.kept,
            carried: self.carried_dots(self.tape_edge(frame), price_range),
            tape_edge: self.tape_edge(frame),
            feed_gaps: &self.feed_gaps,
            outgoing: self.shown_outgoing(),
        }
    }

    /// The dots a held tape carries onto `edge`'s clock in place of a
    /// projection; none once they leave most of the window bare, where the
    /// groups the pane keeps are drawn instead.
    pub(super) fn carried_dots(
        &self,
        edge: Option<LiveEdge>,
        price_range: (f64, f64),
    ) -> Option<Arc<CarriedTape>> {
        let edge = edge?;
        let held = !self.tape_end.is_live() && self.config.native_tape();
        let motion = self.tape_motion.borrow();
        let whole = (self.published.past_tape.as_ref()).filter(|past| !past.is_partial());
        let ask = whole.map(|past| (past_key(past), held_span(past, edge)));
        motion
            .carry(held, ask, PriceWindow::from_f64_range(price_range))
            .filter(|_| !motion.outrun() && motion.last_carried(window_of(edge)).is_some())
    }

    /// Whether the frame opened last moves the held tape
    /// ([`quantick_orderflow::projection::MovingTape::open_frame`]), or its
    /// book still crossfades in ([`quantick_orderflow::projection::PlacedPastHeat::fading`]),
    /// or the candles' does ([`quantick_orderflow::kept_screen::KeptScreen::fading`]),
    /// or a tape of another look has not gone yet:
    /// the shell paints again soon after one.
    #[must_use]
    pub fn tape_moving(&self) -> bool {
        self.tape_motion.borrow().moving()
            || self.past_heat.borrow().fading()
            || self.kept.fading()
            || self.outgoing.is_some()
    }

    /// The shell's word that a pointer is down, which keeps a held tape
    /// moving ([`quantick_orderflow::projection::MovingTape::note_gesture`]).
    pub fn note_tape_gesture(&self, active: bool) {
        self.tape_motion.borrow_mut().note_gesture(active);
    }

    /// Tape projections since the pane opened ([`quantick_orderflow::projection::MovingTape::projections`]).
    #[must_use]
    pub fn tape_projections(&self) -> u64 {
        self.tape_motion.borrow().projections()
    }

    /// `pass`'s bubbles, and the tape's dots kept to carry when they were
    /// projected: a held tape paints them with the dots it carried beside.
    /// A projection that lands no dot while the dots carried still show on
    /// this clock, a regroup or a read still running, paints those instead
    /// and keeps them: the tape never drops the dots it drew. A past tape
    /// folded over the whole window is believed when it holds none, a live one
    /// once no regroup runs.
    pub(super) fn project_bubbles(&self, pass: &BubblePass<'_>) -> PaintedBubbles {
        *self.tape_style.borrow_mut() = Some(pass.style.clone());
        let painted = pane::painted_bubbles(pass);
        let landed = |painted: &PaintedBubbles| {
            painted
                .tape()
                .is_some_and(|tape| tape.marks.iter().any(|mark| mark.live))
        };
        let folded = |window: (i64, i64)| {
            if pass.tape_live {
                return !self.tape_rebuilds.borrow().is_running();
            }
            (self.published.past_tape.as_ref())
                .filter(|past| !past.is_partial())
                .is_some_and(|past| past.from_ms <= window.0 && window.1 <= past.until_ms)
        };
        if pass.carried.is_none()
            && let Some(edge) = pass.tape_edge
            && let window = window_of(edge)
            && !folded(window)
            && !landed(&painted)
            && let Some(carried) = self.tape_motion.borrow().last_carried(window)
        {
            let kept = pane::painted_bubbles(&BubblePass {
                carried: Some(carried),
                ..pass.clone()
            });
            if landed(&kept) {
                return kept;
            }
        }
        let (Some(tape), Some(edge), None) = (painted.tape(), pass.tape_edge, &pass.carried) else {
            return painted;
        };
        let Some(prices) = PriceWindow::from_f64_range(pass.price_range) else {
            return painted;
        };
        let past = self
            .published
            .past_tape
            .as_ref()
            .filter(|_| !pass.tape_live);
        let covered = past.map_or(window_of(edge), |past| held_span(past, edge));
        let answered = past.map_or(pass.tape_live, |past| !past.is_partial());
        if !answered || covered.0 >= covered.1 {
            // Kept, it would answer for a stretch the worker has not read.
            return painted;
        }
        let carried = self.tape_motion.borrow_mut().projected(
            Arc::clone(tape),
            prices,
            covered,
            past.map(past_key),
        );
        if past.is_none() {
            return painted;
        }
        pane::painted_bubbles(&BubblePass {
            carried: Some(carried),
            ..pass.clone()
        })
    }

    /// Hold the tab's feed gaps, as its seams remember them, for the tape
    /// to mark where it crosses one ([`BubblePass::feed_gaps`]).
    pub fn note_feed_gaps(&mut self, gaps: &[quantick_sources::feed_event::FeedGap]) {
        self.feed_gaps.clear();
        (self.feed_gaps).extend(gaps.iter().map(|gap| (gap.from_ms, gap.to_ms)));
    }

    /// This frame's bubbles ([`pane::painted_bubbles`]), placed for the
    /// depth pass, which carves around them, and kept for the bubble pass
    /// that paints them ([`Self::painted_bubbles`]).
    pub fn place_bubbles(&self, pass: &BubblePass<'_>) -> Option<Ref<'_, PaintedBubbles>> {
        let placed = self.project_halves(pass);
        self.painted_axis.set(Some(pass.price_range));
        *self.placed.borrow_mut() = Some((self.halves_key(pass.frame), placed));
        Ref::filter_map(self.placed.borrow(), |placed| {
            placed.as_ref().map(|(_, painted)| painted)
        })
        .ok()
    }

    /// The price axis the last depth pass painted the book on
    /// ([`Self::place_bubbles`]), for the pointer to read rows where they are.
    #[must_use]
    pub fn painted_axis(&self) -> Option<(f64, f64)> {
        self.painted_axis.get()
    }

    /// The bubbles the bubble pass paints: those [`Self::place_bubbles`] placed
    /// for this frame, or placed now when no depth pass did.
    pub fn painted_bubbles(&self, pass: &BubblePass<'_>) -> PaintedBubbles {
        let key = self.halves_key(pass.frame);
        match self.placed.borrow_mut().take() {
            Some((placed_for, painted)) if placed_for == key => painted,
            _ => self.project_halves(pass),
        }
    }

    /// The native tape's clock: its prints and its past book are placed on it.
    pub fn tape_edge(&self, frame: &VisibleOrderflow) -> Option<LiveEdge> {
        let edge = frame.live_edge.filter(|_| self.config.native_tape())?;
        let window_ms = self.config.lane_window_ms(edge.reference_ms);
        Some(self.tape_end.edge(edge, self.lane_now_ms(), window_ms))
    }

    /// Where the tape's right edge is held.
    #[must_use]
    pub fn tape_end(&self) -> TapeEnd {
        self.tape_end
    }

    /// Hold the tape at `end`, clamped to now and the retained tape; the
    /// engine hears only a move.
    pub fn set_tape_end(&mut self, end: TapeEnd) {
        let before = self.tape_end;
        self.clamp_tape_end(end);
        if self.tape_end != before {
            self.tape_end_moves = self.tape_end_moves.wrapping_add(1);
        }
    }

    fn clamp_tape_end(&mut self, end: TapeEnd) {
        let live = self
            .cached_live_end_ms()
            .filter(|_| self.config.native_tape());
        let (window, retained) = self.tape_bounds();
        let end = live.map_or(TapeEnd::Live, |live| end.reclamped(live, window, retained));
        if self.tape_end.is_live() && !end.is_live() {
            self.seed_held_heat();
            // The held tape goes on from the groups on screen.
            let dots = self.tape_dots.get_mut();
            *dots = self.tape_rebuilds.get_mut().take_displayed(dots);
        }
        if std::mem::replace(&mut self.tape_end, end) != end {
            self.worker.send(BookCommand::TapeEnd(end.past_ms()));
        }
    }

    /// Carry the live lane's book onto the tape held out of live
    /// ([`PastHeat::from_live_lane`]): the switch keeps every band it showed.
    fn seed_held_heat(&mut self) {
        let frame = self.last_frame();
        if let Some(heat) =
            frame.and_then(|frame| PastHeat::from_live_lane(&frame.projection, frame.slot_count))
        {
            self.past_heat.get_mut().seed(heat);
        }
    }

    /// A horizontal drag of `delta_px` over a tape `span_px` wide.
    pub fn pan_tape(&mut self, delta_px: f32, span_px: f32) {
        let ((window, retained), live) = (self.tape_bounds(), self.cached_live_end_ms());
        let end = self.tape_end.panned(
            delta_px,
            span_px,
            live.unwrap_or_default(),
            window,
            retained,
        );
        self.set_tape_end(end);
    }

    /// First instant the retained tape is complete from, as last published.
    #[must_use]
    pub fn tape_retained_from_ms(&self) -> Option<i64> {
        self.published.tape_retained_from_ms
    }

    /// The tape's window, resolved against its last frame's reference, and
    /// where its retained tape begins.
    #[must_use]
    pub fn tape_bounds(&self) -> (i64, Option<i64>) {
        let edge = self.last_frame().and_then(|frame| frame.live_edge);
        let reference = edge.map_or(PENDING_LANE_REFERENCE_MS, |edge| edge.reference_ms);
        (
            self.config.lane_window_ms(reference),
            self.tape_retained_from_ms(),
        )
    }

    /// The live strip's rows: see [`forming_rows`].
    pub fn live_strip_rows(
        &self,
        bar_open_ms: Option<i64>,
        forming: Option<&BarFootprint>,
    ) -> Vec<HistogramRow> {
        // The strip stands left of the divider: its rows are the trail's.
        let trail = self.published.frame_of(LaneSide::Trail);
        let frame = trail.or(self.last_frame()).map(|f| &*f.projection);
        let footprint = forming.filter(|_| self.config.native_tape());
        let grouping = self.published.base_price_grouping;
        forming_rows(frame, grouping, bar_open_ms, footprint)
    }

    pub fn reset_flow_executions(&mut self) {
        self.flow_execution.clear();
        self.flow_paint.get_mut().clear();
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn flow_execution_frame(&self) -> Option<&FlowTapeFrame> {
        self.flow_execution.frame()
    }
    /// The executions FLOW draws, once it draws the candles' in the pane's place.
    pub fn flow_execution_handle(&self) -> Option<&std::sync::Arc<FlowTapeFrame>> {
        (self.flow_execution.frame_handle()).filter(|_| self.flow_execution_replaces_history())
    }
    pub fn flow_execution_snapshot_frame(&self) -> Option<std::sync::Arc<FlowTapeFrame>> {
        self.flow_paint.borrow().frame_for(
            self.flow_execution_handle()?,
            self.flow_config().tick_look(),
            self.flow_config().bubbles.display_scale.candle,
        )
    }
    pub fn note_flow_paint(
        &self,
        source: &std::sync::Arc<FlowTapeFrame>,
        frame: Option<&std::sync::Arc<FlowTapeFrame>>,
    ) {
        self.flow_paint.borrow_mut().record(
            source,
            frame,
            self.flow_config().tick_look(),
            self.flow_config().bubbles.display_scale.candle,
        );
    }
    pub fn flow_execution_progress(&self) -> FlowProgress {
        self.flow_execution.progress()
    }
    pub fn project_flow_executions(
        &mut self,
        state: &ChartState,
        slots: std::ops::Range<usize>,
        pixels: (f32, f32),
        range: (f64, f64),
        clip: (f64, f64),
    ) {
        let tick_bubbles = self.flow_config().volume_dots.tick_bubbles;
        quantick_chart::flow_execution::project_styled_flow_executions(
            self.flow_execution_active(),
            state,
            &mut self.flow_execution,
            quantick_chart::flow_execution::FlowChartView {
                slots,
                pixels,
                range,
                clip,
                tick_bubbles,
            },
        );
    }
}

/// The market time `edge`'s clock shows.
fn window_of(edge: LiveEdge) -> (i64, i64) {
    (edge.now_ms.saturating_sub(edge.window_ms), edge.now_ms)
}

/// The market time a held tape on `edge`'s clock asks dots for: its window
/// cut to `past`'s blocks.
fn held_span(past: &PastTape, edge: quantick_orderflow::LiveEdge) -> (i64, i64) {
    let start = edge.now_ms.saturating_sub(edge.window_ms);
    (start.max(past.from_ms), edge.now_ms.min(past.until_ms))
}

/// The address of the past tape a held tape's dots were projected from.
fn past_key(past: &Arc<PastTape>) -> usize {
    Arc::as_ptr(past) as usize
}
