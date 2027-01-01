//! The headless half of a chart pane: its series, the history recut behind
//! it, the indicator worker and the columns it answers with, the forming
//! bar's lane, the pan/zoom model, the bar rule and the drawings anchored to
//! the bars. The window's pane wraps this with what it draws and measures.
//!
//! Two series compose one slot space — the venue prefix first, then the bars
//! the engine cut from prints — and every lookup is written once against that
//! composition, in `quantick_chart::pane_series`, so the drawings, the
//! indicators and the control plane read the same slot for the same instant.

mod history_worker;

use std::ops::Range;

use quantick_backpressure::progress::ProgressSnapshot;
use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::day_turn::DayTurn;
use quantick_chart::indicator_session::{
    IndicatorCommand, IndicatorSource, IndicatorWorker, SlotId,
};
use quantick_chart::indicator_views::{IndicatorViews, MAX_PANES, PaneSizing};
use quantick_chart::live_strip::LIVE_STRIP_WIDTH_PX;
use quantick_chart::pane_series::PaneSeriesRead;
use quantick_chart::price_view::PriceView;
use quantick_chart::state::{BarConfiguration, ChartState, SpecSelector};
use quantick_chart::style::ChartStyle;
use quantick_chart_interaction::pane::Model;
use quantick_chart_interaction::pane_history::PrefixInstallEffect;
use quantick_chart_interaction::viewport::{FLOW_OPENING_PX_PER_BAR, Viewport};
use quantick_drawings::gesture::{
    Band, DrawingProjection, PaneGestures, PaneMarksMut, SharedMarksMut, band_of,
};
use quantick_drawings::{DrawingTool, TextSpacing};
use quantick_engine::civil::{TzOffset, day_starts};
use quantick_engine::time_bucket::DAY_MS;
use quantick_engine::{Bar, Trade};
use quantick_layers::{ChartLayer, LayerActions, LayerBlock, LayerState};
use quantick_orderflow::LaneSide;
use quantick_sources::config::FeedCapabilities;
use quantick_stores::pane_style::PanePresentation;
use quantick_workspace::layout_document::LayoutId;
use quantick_workspace::pane_layout::PaneLayout;
use rust_decimal::Decimal;

use crate::pane_layers::{FlowLayers, PaneLayerRead, PaneLayerWrite};
use crate::series::{PaneSeries, SeriesEffect};
pub use history_worker::HistoryWorker;

/// The marks of one pane and their undo history.
pub type Drawings = quantick_drawings::Drawings<DrawingTool>;

/// What the series tells the order-flow view beside it. A time pane has
/// none; a flow pane's view hears every print and every grid change.
pub trait PaneFlow {
    fn record_trade(&mut self, trade: &Trade);
    /// Prints the feed delivered as history, oldest first: real prints, recorded beside the
    /// live ones, handed over in one batch.
    fn record_history(&mut self, trades: &[Trade]);
    fn observe_tape_price_grid(&mut self, step: Decimal, reference_price: Option<Decimal>);
    fn reset_flow_executions(&mut self);
    /// Whether the price range drawn next is the trader's own zoom.
    fn hold_price_zoom(&mut self, _held: bool) {}
    /// The progress of the worker this flow owns, if it owns one.
    fn worker_progress(&self) -> Option<ProgressSnapshot> {
        None
    }
}

/// A view that hears nothing: what a test pane carries.
impl PaneFlow for () {
    fn record_trade(&mut self, _: &Trade) {}
    fn record_history(&mut self, _: &[Trade]) {}
    fn observe_tape_price_grid(&mut self, _: Decimal, _: Option<Decimal>) {}
    fn reset_flow_executions(&mut self) {}
}

/// A shell's wrapper around the flow it derefs to. Marking a wrapper is its
/// whole [`PaneFlow`]: every door passes through to the flow beneath, so a
/// new door is one method here, not one in every shell.
pub trait FlowWrapper: std::ops::DerefMut<Target: PaneFlow> {}

impl<W: FlowWrapper> PaneFlow for W {
    fn record_trade(&mut self, trade: &Trade) {
        (**self).record_trade(trade);
    }
    fn record_history(&mut self, trades: &[Trade]) {
        (**self).record_history(trades);
    }
    fn observe_tape_price_grid(&mut self, step: Decimal, reference_price: Option<Decimal>) {
        (**self).observe_tape_price_grid(step, reference_price);
    }
    fn reset_flow_executions(&mut self) {
        (**self).reset_flow_executions();
    }
    fn hold_price_zoom(&mut self, held: bool) {
        (**self).hold_price_zoom(held);
    }
    fn worker_progress(&self) -> Option<ProgressSnapshot> {
        (**self).worker_progress()
    }
}

/// What a recut keeps from the series it replaced: see
/// [`PaneCore::begin_recut`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecutMark {
    /// The market time at the view's right edge: the new series cuts the
    /// same trades into a different number of bars, so the old right-edge
    /// index may not exist in it at all.
    anchor_ms: Option<i64>,
    /// The slots the drawings are anchored to, whose bar indices mean
    /// nothing in the new cut.
    old_slots: usize,
}

/// Hears each bar a live print closed: the pane, the bar, its point of
/// control, and the bar's slot.
pub type CloseObserver<'a, S> = dyn FnMut(&S, &Bar, Option<Decimal>, usize) + 'a;

/// One pane's headless state. `T` runs the history recut; `F` is the
/// order-flow view a flow pane carries.
pub struct PaneCore<T: WorkerThreads, F> {
    /// Namespaces this pane's interaction ids. Ids are the one piece of
    /// gesture state the UI keeps on our behalf, so two panes sharing an id
    /// would share a drag.
    pub id: u64,
    /// The engine's bars and the venue prefix in front of them, composed where they are read
    /// ([`Self::slots`], [`Self::closed_bar`], the rebuild payload, the draw).
    pub series: PaneSeries,
    pub history_worker: HistoryWorker<T>,
    /// The tape, and everything read off it: the live lane, the heatmap, the bubbles, the live
    /// strip. `None` is what makes a time pane a time pane: §11 keeps the flow layers on the flow
    /// pane, and a pane that never draws them has no business running a book worker thread.
    pub orderflow: Option<F>,
    /// Background thread owning the `IndicatorHost`; the UI only sends
    /// commands and applies the delta events back.
    pub indicator_worker: IndicatorWorker,
    /// The UI's copy of every indicator's plot columns.
    pub indicators: IndicatorViews,
    /// The bar rule this pane is on, and the parameter every other kind is
    /// holding for the trader — see [`SpecSelector`].
    pub spec: SpecSelector,
    // Pan/zoom navigation over the bar series. It owns the history pane only:
    // the live lane is a band of screen to its right that answers to nothing
    // it does.
    pub model: Model,
    /// User drawings live entirely in the overlay layer, never in market
    /// state, so chart/backtest/bot determinism stays untouched.
    pub drawings: Drawings,
    /// A drawing gesture in flight — see [`PaneGestures`].
    pub gestures: PaneGestures,
    /// Headless pane binding; the workspace session owns authoritative membership.
    pub layout: PaneLayout<BarConfiguration>,
    /// Whether this pane's on-chart indicator legend is folded to its count puck. Per pane, not per
    /// window: a split is two readings of the same market, and the corner pressure that makes a
    /// trader fold the flow pane's legend (bubbles, book, the position HUD) is absent on the time
    /// pane. Expanded by default.
    pub legend_collapsed: bool,
    /// Requested switches not already owned by another feature, and the
    /// headless catalog that resolves policy for every layer.
    pub layers: LayerState,
    /// Layer rows its menu chose, which the window runs as the hand's calls.
    pub menu_layers: Vec<(ChartLayer, bool)>,
    /// The candle footprint layer and candle style as this pane has them.
    pub presentation: PanePresentation,
    /// Manual price-axis pan/zoom (auto-fit until the user drags vertically).
    price_view: PriceView,
    pub(crate) hand: PaneHand,
    /// It has an order in it ([`Self::keep_hand`]).
    pub(crate) hand_keeps: bool,
    /// The side the held primary button went down on ([`Self::order_side`]).
    pub(crate) order_press: Option<LaneSide>,
    /// A pan moved the view with the hand ([`Self::take_pan`]).
    pub(crate) hand_panned: bool,
    /// The pane's own bars at the last hand, and the time of the first.
    pub(crate) hand_bars: (usize, Option<i64>),
}

/// What the trader's hand does on a pane, and when, on the host's monotonic
/// clock in seconds.
#[derive(Debug, Clone, Copy, Default)]
pub struct PaneHand {
    /// It holds something drawn there: a button down, a drawing half placed,
    /// an order aimed.
    pub held: bool,
    /// It works there: held, or the wheel turning, a menu or a text open.
    pub busy: bool,
    pub now: f64,
}

impl<T: WorkerThreads, F> PaneCore<T, F> {
    /// The price view of `side`; both share one for now. A pointer reads the side
    /// `quantick_chart::pane_split::side_at` answers, a drawing always the trail.
    #[must_use]
    pub fn price_view_of(&self, side: LaneSide) -> &PriceView {
        match side {
            LaneSide::Trail | LaneSide::Tape => &self.price_view,
        }
    }

    /// [`Self::price_view_of`], to write.
    pub fn price_view_mut(&mut self, side: LaneSide) -> &mut PriceView {
        match side {
            LaneSide::Trail | LaneSide::Tape => &mut self.price_view,
        }
    }

    /// Measure the inside price tags on every price view this pane owns, so
    /// neither side drifts from the other's tag clearance when they diverge.
    pub fn measure_inside_tags(&mut self, metrics: &quantick_appearance::AxisMetrics) {
        for side in [LaneSide::Trail, LaneSide::Tape] {
            self.price_view_mut(side).measure_inside_tags(metrics);
        }
    }

    /// Advance `side`'s price view to follow the newest bar on `auto_range`.
    pub fn follow_price(
        &mut self,
        side: LaneSide,
        auto_range: (f64, f64),
        edge: quantick_chart::price_view::LiveFrame,
    ) -> bool
    where
        F: PaneFlow,
    {
        let newest = self
            .series
            .state
            .partial()
            .or_else(|| self.series.state.bars().last());
        let view = match side {
            LaneSide::Trail | LaneSide::Tape => &mut self.price_view,
        };
        let moved = view.follow(newest, auto_range, edge);
        if let Some(flow) = &mut self.orderflow {
            flow.hold_price_zoom(!view.is_auto());
        }
        moved
    }

    /// The split borrows a pane's context menu writes for `side`.
    pub fn menu_parts_mut(
        &mut self,
        side: LaneSide,
    ) -> (
        PaneLayerWrite<'_, F>,
        &mut Model,
        &mut PaneGestures,
        &mut PriceView,
        PaneSeriesRead<'_>,
        Option<&quantick_stores::market_settings::DrawingKey>,
    ) {
        let layer = PaneLayerWrite {
            pane: self.id,
            layers: &mut self.layers,
            orderflow: self.orderflow.as_mut(),
            state: &self.series.state,
            presentation: &mut self.presentation,
            drawings: &mut self.drawings,
        };
        let price_view = match side {
            LaneSide::Trail | LaneSide::Tape => &mut self.price_view,
        };
        (
            layer,
            &mut self.model,
            &mut self.gestures,
            price_view,
            self.series.read(&self.spec),
            self.layout.drawings_key.as_ref(),
        )
    }
}

impl<T: WorkerThreads, F: PaneFlow> PaneCore<T, F> {
    /// Every worker this pane owns, by kind, with its progress now. The one
    /// list the worker diagnostics and the live-envelope figures both read,
    /// so a worker added to a pane cannot be observed by one and missed by
    /// the other.
    pub fn workers(&self) -> impl Iterator<Item = (&'static str, ProgressSnapshot)> + use<T, F> {
        let flow = self.orderflow.as_ref().and_then(PaneFlow::worker_progress);
        std::iter::once(("indicator", self.indicator_worker.progress()))
            .chain(flow.map(|progress| ("orderflow", progress)))
    }

    /// A pane on `spec`, its indicators on `indicator_worker`, its marks in
    /// `drawings`, its layer switches over `layers`' catalog; `orderflow`
    /// makes it a flow pane.
    pub fn new(
        id: u64,
        spec: BarConfiguration,
        orderflow: Option<F>,
        indicator_worker: IndicatorWorker,
        drawings: Drawings,
        layers: LayerState,
    ) -> Self {
        let price_view = PriceView::for_pane(orderflow.is_some());
        let mut model = Model {
            selection: drawings.selection_handle(),
            ..Default::default()
        };
        if orderflow.is_some() {
            model.viewport.open_at_px_per_bar(FLOW_OPENING_PX_PER_BAR);
        }
        Self {
            id,
            series: PaneSeries::new(ChartState::new(spec)),
            history_worker: HistoryWorker::default(),
            orderflow,
            indicator_worker,
            indicators: IndicatorViews::new(),
            // Defaults for every kind, with the initial spec's parameter applied.
            spec: SpecSelector::new(spec),
            model,
            drawings,
            gestures: PaneGestures::default(),
            layout: PaneLayout::default(),
            legend_collapsed: false,
            layers,
            menu_layers: Vec::new(),
            presentation: PanePresentation::default(),
            price_view,
            hand: PaneHand::default(),
            hand_keeps: false,
            order_press: None,
            hand_panned: false,
            hand_bars: (0, None),
        }
    }

    /// The scales a note on `on` is shown at: this pane's pixels per bar and,
    /// when `on` sits on one of `bands` that has a scale, its pixels per value.
    #[must_use]
    pub fn text_spacing(
        &self,
        bands: &[Band],
        on: Option<&quantick_drawings::Drawing<DrawingTool>>,
    ) -> TextSpacing {
        let scale = on.and_then(|drawing| band_of(bands, drawing)?.scale);
        TextSpacing::at(self.model.viewport.px_per_bar(), scale.as_ref())
    }

    /// Current membership, or the pending imported/opening choice before seeding.
    #[must_use]
    pub fn layout_id(&self) -> Option<LayoutId> {
        self.layout.layout_id()
    }
    #[must_use]
    pub fn layout_seeded(&self) -> bool {
        self.layout.seeded()
    }
    pub fn request_opening_layout(&mut self, id: Option<LayoutId>) {
        self.layout.request_opening(id);
    }

    pub fn series_read(&self) -> PaneSeriesRead<'_> {
        self.series.read(&self.spec)
    }

    pub fn drawing_projection(&self) -> DrawingProjection<'_> {
        DrawingProjection {
            series: self.series_read(),
            viewport: &self.model.viewport,
            indicators: &self.indicators,
        }
    }

    /// This pane's store beside the projection an edit from another pane
    /// resolves through — see [`SharedMarksMut`].
    pub fn shared_marks_mut(&mut self) -> SharedMarksMut<'_> {
        SharedMarksMut {
            projection: DrawingProjection {
                series: self.series.read(&self.spec),
                viewport: &self.model.viewport,
                indicators: &self.indicators,
            },
            drawings: &mut self.drawings,
        }
    }

    /// This pane's drawing gesture and store, mutably, beside the projection
    /// they resolve through: the split borrow a drawing gesture's frame takes.
    pub fn drawing_gestures(
        &mut self,
    ) -> (&mut PaneGestures, &mut Drawings, DrawingProjection<'_>) {
        (
            &mut self.gestures,
            &mut self.drawings,
            DrawingProjection {
                series: self.series.read(&self.spec),
                viewport: &self.model.viewport,
                indicators: &self.indicators,
            },
        )
    }

    /// This pane's store and its gesture's copy of the anchors, beside the
    /// series they anchor to — see [`PaneMarksMut`].
    pub fn marks_mut(&mut self) -> PaneMarksMut<'_> {
        PaneMarksMut {
            drawings: &mut self.drawings,
            gestures: &mut self.gestures,
            series: self.series.read(&self.spec),
        }
    }

    /// Put this pane on `spec` outright, selectors included. Startup-scoped: the caller is a
    /// workspace restoring the bar rule this pane was last read on, into a pane that has not drawn
    /// a frame yet; a live change goes through [`SpecSelector::pending`] so the frame carrying it
    /// paints the loading overlay before the rebuild replays the tape.
    ///
    /// The selectors move with the spec because the header's bars menu reads them: setting the state alone
    /// would restore a chart whose own controls disagreed with it, and the first touch of the
    /// parameter would snap it back to a rule the trader never chose.
    pub fn set_spec(&mut self, spec: impl Into<BarConfiguration>) {
        let spec = spec.into();
        let changed = self.series.state.spec() != &spec;
        self.spec.set(spec);
        self.series.state.set_spec(spec);
        if changed {
            self.bump_pagination_revision();
        }
    }

    /// Re-cut every retained print from the retained deal-counter readings.
    pub fn rebuild_bars(&mut self) {
        self.series.state.rebuild_bars();
        self.bump_pagination_revision();
    }

    /// Revision protecting the closed-bar prefix exposed through paginated
    /// chart-window reads. Live appends do not advance it; rewrites do.
    #[must_use]
    pub fn pagination_revision(&self) -> u64 {
        self.model.history.revision()
    }

    pub fn bump_pagination_revision(&mut self) {
        self.model.history.changed();
    }

    /// Whether the trader's hand works on the pane now.
    #[must_use]
    pub fn hand_busy(&self) -> bool {
        self.hand.busy
    }

    // The slot reads, each one line onto the composed series that owns its
    // rule and its documentation: `quantick_chart::pane_series::PaneSeriesRead`.
    pub fn slots(&self) -> usize {
        self.series_read().slots()
    }
    pub fn closed_slots(&self) -> usize {
        self.series_read().closed_slots()
    }
    pub fn seam_slot(&self) -> usize {
        self.series_read().seam_slot()
    }
    pub fn partial_bucket_slot(&self) -> Option<usize> {
        self.series_read().partial_bucket_slot()
    }
    pub fn closed_bar(&self, slot: usize) -> Option<&Bar> {
        self.series_read().closed_bar(slot)
    }
    pub fn slot_open_time(&self, slot: usize) -> Option<i64> {
        self.series_read().slot_open_time(slot)
    }
    pub fn slot_at_time(&self, ms: i64) -> Option<usize> {
        self.series_read().slot_at_time(ms)
    }
    pub fn covering_slot_at_time(&self, ms: i64) -> Option<usize> {
        self.series_read().covering_slot_at_time(ms)
    }
    pub fn covered_window(&self) -> Option<(i64, i64)> {
        self.series_read().covered_window()
    }
    pub fn right_edge_time(&self) -> Option<i64> {
        self.series_read().right_edge_time(&self.model.viewport)
    }

    /// Reserve a slot and ask the worker to instantiate `source` behind it.
    pub fn add_indicator(&mut self, source: IndicatorSource) -> SlotId {
        let slot = self.indicators.allocate_slot(source.kind_id());
        self.indicator_worker
            .send(IndicatorCommand::Add { slot, source });
        slot
    }

    /// Ask the worker to replay the chart's bars from scratch — the one
    /// command behind spec switches, prepended history and source resets, so
    /// indicators inherit correct behavior for every rebuild path.
    pub fn send_indicator_rebuild(&mut self) {
        if let Some(owner) = self.orderflow.as_mut() {
            owner.reset_flow_executions();
        }
        self.replay_indicators();
    }

    /// Replay the bars into the indicators alone: a ladder refold's need,
    /// and a script's that starts reading the book.
    pub(crate) fn replay_indicators(&mut self) {
        let made = self.series.state.take_replay();
        self.indicator_worker.send(IndicatorCommand::Rebuild(
            self.series_read().closed_footprint_bars_after(made),
            self.series_read().partial_footprint_bar(),
        ));
        self.publish_partial();
    }

    /// Apply what [`PaneSeries::install_venue_prefix`] decided to
    /// the view; whether the prefix or the seam lead changed.
    pub fn install_venue_history(
        &mut self,
        bars: Vec<Bar>,
        lead: Option<Bar>,
        covers_seam: bool,
        seam: Option<crate::SeamTrace>,
    ) -> bool {
        let (history, id) = (&mut self.model.history, self.id);
        let install = self
            .series
            .install_venue_prefix(history, id, bars, lead, covers_seam, seam);
        self.apply_series_effects(install.effects);
        install.changed
    }

    /// Carry out what the pane's series decided, in order.
    pub fn apply_series_effects(&mut self, effects: impl IntoIterator<Item = SeriesEffect>) {
        use PrefixInstallEffect::{
            RebuildIndicators, ShiftDrawings, ShiftIndicatorRows, ShiftViewport,
        };
        for effect in effects {
            match effect {
                SeriesEffect::Prefix(ShiftViewport(delta)) => {
                    self.model.viewport.shift_right_edge(delta)
                }
                SeriesEffect::Prefix(ShiftDrawings(delta)) => self.marks_mut().shift_bars(delta),
                SeriesEffect::Prefix(ShiftIndicatorRows(added)) => {
                    self.indicators.shift_rows(added)
                }
                SeriesEffect::Prefix(RebuildIndicators) => self.send_indicator_rebuild(),
                SeriesEffect::ReanchorViewport { slot, offset } => {
                    self.model.viewport.reanchor_history(slot, offset)
                }
                SeriesEffect::ReanchorDrawings(old_slots) => self.reanchor_drawings(old_slots),
                SeriesEffect::BackfillIndicators(slots) => {
                    let mut history = self.series_read().closed_footprint_bars();
                    history.truncate(slots);
                    self.indicator_worker
                        .send(IndicatorCommand::Backfilled(history));
                }
                SeriesEffect::PublishPartial => self.publish_partial(),
                SeriesEffect::PublishTapePriceStep => self.publish_tape_price_step(),
                SeriesEffect::ReplayIndicators => self.replay_indicators(),
            }
        }
    }

    /// Apply the indicator worker's deltas, before the draw reads columns.
    pub fn apply_indicator_events(&mut self) {
        self.drain_indicator_events();
        let worker = &mut self.indicator_worker;
        let rebuild = self
            .series
            .indicator_row_drift(self.id, &mut self.indicators, |views| {
                let counts = worker.progress().counts;
                // Bars held for their book facts are in flight too.
                let idle = counts.queued + counts.inflight + counts.parked + counts.deferred == 0
                    && worker.held_for_books() == 0;
                if idle {
                    worker
                        .drain_events()
                        .into_iter()
                        .for_each(|event| views.apply(event));
                }
                idle
            });
        self.apply_series_effects(rebuild);
        // Prints are built only while a script reads them; the history it
        // has not seen them on is replayed once.
        let wants = self.indicators.reads("prints");
        if self.series.state.print_ranges_mut().want(wants) && wants {
            self.replay_indicators();
        }
    }

    fn drain_indicator_events(&mut self) {
        for event in self.indicator_worker.drain_events() {
            self.indicators.apply(event);
        }
    }

    /// Hand the tape's own price grid — and the magnitude it prints at — to
    /// the order-flow engine, which sizes the capture bucket, and through it
    /// the footprint ladder's rows and the volume profile folded from them.
    ///
    /// Called after every ingest because the answer can only arrive after
    /// prints have. The view sends a command only when the answer changes, and
    /// a running GCD changes it a handful of times per session at most.
    fn publish_tape_price_step(&mut self) {
        // The engine first: a time pane has none, `panes_mut` fans every print
        // to it too, and a tuple scrutinee would read the grid before finding
        // that out — paying a read per print on a pane that can never use it.
        let Some(orderflow) = self.orderflow.as_mut() else {
            return;
        };
        if let Some(step) = self.series.state.tape_price_step() {
            orderflow.observe_tape_price_grid(step, self.series.state.tape_reference_price());
        }
    }

    /// Take a backfill batch into the series and hand the indicators the bars
    /// it produced.
    pub fn ingest_backfill(&mut self, trades: &[Trade]) {
        if let Some(orderflow) = self.orderflow.as_mut() {
            orderflow.record_history(trades);
        }
        let effects = self.series.ingest_backfill(&mut self.model.history, trades);
        self.apply_series_effects(effects);
    }

    /// Prepend older trades, keeping the view and the marks on the bars they
    /// were on, and return how many net bars the trades added.
    pub fn prepend_history(&mut self, trades: &[Trade]) -> usize {
        let (history, viewport) = (&mut self.model.history, &self.model.viewport);
        let (added, effects) = self
            .series
            .prepend_history(history, viewport, &self.spec, trades);
        self.apply_series_effects(effects);
        added
    }

    /// Queue a large recut without replacing the readable chart.
    pub fn receive_history(&mut self, trades: std::sync::Arc<Vec<Trade>>, defer: bool) -> bool {
        if defer {
            self.history_worker.enqueue(trades);
            true
        } else {
            self.prepend_history(&trades);
            false
        }
    }

    pub fn history_pending(&self) -> bool {
        self.history_worker.pending()
    }

    pub fn history_failed(&self) -> bool {
        self.history_worker.failed()
    }
    pub fn retry_history(&mut self) -> bool {
        self.history_worker.retry()
    }

    /// Hold this pane's rebuild while a history run pages; release to
    /// rebuild once with everything it brought.
    pub fn hold_history(&mut self, held: bool) {
        self.history_worker.hold(held);
    }

    /// Pages this pane accepted and has not published yet.
    pub fn unpublished_history(&self) -> Vec<std::sync::Arc<Vec<Trade>>> {
        self.history_worker.unpublished_pages()
    }

    /// Install a complete recut and catch up the live tail before moving anchors.
    pub fn prepare_history(&mut self) -> bool {
        self.history_worker.poll(&self.series.state)
    }

    pub fn install_history(&mut self) -> bool {
        let Some(candidate) = self.history_worker.take_ready(&self.series.state) else {
            return false;
        };
        let (history, viewport) = (&mut self.model.history, &self.model.viewport);
        let (old, effects) = self
            .series
            .install_recut(history, viewport, &self.spec, candidate);
        self.apply_series_effects(effects);
        self.history_worker.retire(old);
        true
    }

    /// Cut the bars by `spec` beside the frame; the chart keeps the bars it
    /// has until [`Self::take_recut`] hands the new ones over.
    pub fn recut_beside(&mut self, spec: BarConfiguration) {
        self.history_worker.recut_to(spec);
    }

    /// The bar rule being cut beside the frame, if any.
    #[must_use]
    pub fn recut_pending(&self) -> Option<BarConfiguration> {
        self.history_worker.recut_pending()
    }

    /// Whether the worker gave that rule up, so it must be cut here.
    #[must_use]
    pub fn recut_failed(&self) -> bool {
        self.history_worker.recut_failed()
    }

    /// The bar rule the trader chose: the one being cut, or else the one
    /// shown.
    #[must_use]
    pub fn chosen_spec(&self) -> BarConfiguration {
        self.recut_pending()
            .unwrap_or_else(|| *self.series.state.spec())
    }

    /// Stay on the bars shown: the switch under way was taken back.
    pub fn cancel_recut(&mut self) {
        self.history_worker.cancel_recut();
    }

    /// The bars cut beside the frame, once they hold every live print and
    /// still follow the rule selected.
    pub fn take_recut(&mut self) -> Option<ChartState> {
        if self.recut_pending() != Some(self.spec.spec()) {
            return None;
        }
        self.history_worker.poll(&self.series.state);
        self.history_worker.take_recut(&self.series.state)
    }

    /// Show the bars [`Self::take_recut`] handed over, as [`Self::set_spec`]
    /// shows those it cuts itself.
    pub fn install_recut(&mut self, cut: ChartState) {
        let old = std::mem::replace(&mut self.series.state, cut);
        self.history_worker.retire(old);
        self.bump_pagination_revision();
    }

    /// Re-cut the series with `recut`, keeping what the view and the marks
    /// need to find their market time again in [`Self::finish_recut`]. The
    /// host folds its venue prefix and rebuilds the indicators in between,
    /// so the view resolves against the series the trader will look at.
    pub fn begin_recut(&mut self, recut: impl FnOnce(&mut Self)) -> RecutMark {
        let mark = RecutMark {
            anchor_ms: self.right_edge_time(),
            old_slots: self.slots(),
        };
        recut(self);
        // Bars cut again are not bars the market opened under the hand.
        self.hand_bars = Default::default();
        mark
    }

    /// Put the view and the marks back on the market time `mark` kept, in
    /// this pane's new bar space. Nothing is lost, so nothing is announced.
    pub fn finish_recut(&mut self, mark: RecutMark) {
        let slot = mark.anchor_ms.and_then(|ms| self.slot_at_time(ms));
        let slots = self.slots();
        self.model.viewport.reanchor(slot, slots);
        self.reanchor_drawings(mark.old_slots);
    }

    /// See [`PaneMarksMut::reanchor`].
    pub fn reanchor_drawings(&mut self, old_slots: usize) {
        self.marks_mut().reanchor(old_slots);
    }

    /// Ask for a re-anchor once there are bars, for drawings adopted onto an
    /// empty series — the layout seeding a pane before its first print.
    /// Asking now would mark every anchor off a series that does not exist.
    pub fn defer_reanchor(&mut self) {
        self.model.history.defer_reanchor(0);
    }

    pub fn settle_pending_reanchor(&mut self) {
        let settled = self
            .series
            .settle_reanchor(&mut self.model.history, &self.spec);
        self.apply_series_effects(settled);
    }

    /// Rewrite the market instants behind the selected object's anchors after
    /// a move that changed their bar positions (drag or keyboard nudge).
    ///
    /// Without this the mark moves on this chart and its shared twin stays
    /// where it was: market time is what the other panes read, so a move that
    /// does not update it has moved only half the object.
    pub fn retime_selected(&mut self) {
        let projection = DrawingProjection {
            series: self.series.read(&self.spec),
            viewport: &self.model.viewport,
            indicators: &self.indicators,
        };
        projection.retime_selected(&mut self.drawings);
    }

    /// Throw away this pane's bars, keeping the spec its own selectors ask
    /// for and the marks the trader drew.
    ///
    /// Called when the market underneath changes — a feed switch, a source
    /// reset — because a bar index means nothing across two streams. The
    /// drawings survive it: their anchors carry market time, so they are
    /// re-expressed against the refilled series rather than discarded
    /// ([`Self::settle_pending_reanchor`]). The re-anchor waits for bars to
    /// exist, because an empty series can answer nothing. The window's pane
    /// wraps this to drop the frame it measured too.
    pub fn reset_series(&mut self) {
        self.reset_series_with(false);
    }

    /// Reset the tape while optionally retaining deal-counter readings for a
    /// rebuild of the same market.
    pub fn reset_series_with(&mut self, keep_readings: bool) {
        self.history_worker.cancel();
        for side in [LaneSide::Trail, LaneSide::Tape] {
            self.price_view_mut(side).forget_framing();
        }
        if let Some(owner) = self.orderflow.as_mut() {
            owner.reset_flow_executions();
        }
        self.series
            .reset(&mut self.model.history, &self.spec, keep_readings);
        self.publish_partial();
        self.model.reset_series_view();
    }

    /// Whether the pane can be swapped under the trader right now. A gesture
    /// in flight — a drag, a half-placed object — may address a band of an
    /// indicator the switch takes off; it is the trader's to finish first.
    #[must_use]
    pub fn layout_facts(&self) -> quantick_workspace::session::PaneFacts {
        let dragging = !matches!(
            self.gestures.drag,
            quantick_drawings::gesture::DrawingDrag::None
        );
        self.drawings.layout_facts(dragging)
    }

    /// Fill a pane opened mid-session from the trades another pane of the same
    /// market already holds, keeping the backfill/live boundary where it was:
    /// a trade that was streamed live must not become "history" just because
    /// this view was opened late.
    pub fn seed_from(
        &mut self,
        trades: &quantick_engine::trade_tape::TradeTape,
        backfill_count: usize,
        deal_samples: &[quantick_engine::DealSample],
    ) {
        let history = &mut self.model.history;
        let effects = self
            .series
            .seed_from(history, trades, backfill_count, deal_samples);
        self.apply_series_effects(effects);
    }

    /// Take one live trade into the series, the tape and the indicators.
    ///
    /// The forming bar is *not* published here: it changes with every print
    /// and only its latest value is ever used, so the caller sends one
    /// [`Self::publish_partial`] at the end of the drain instead. A 500-print
    /// batch was 500 bar clones down the channel for the worker to collapse
    /// back into one. Closed bars stay per trade — each is a distinct event
    /// the indicators have to see.
    ///
    /// `closed_observer` hears each bar the print closed, with its point of control,
    /// at its *composed* slot (venue history prefix + live bars) — the space
    /// the drawings' anchors live in, which is why the tab queues strategy closes from it.
    pub fn ingest_live_trade_observed(
        &mut self,
        trade: &Trade,
        closed_observer: &mut CloseObserver<Self>,
    ) {
        if let Some(orderflow) = self.orderflow.as_mut() {
            orderflow.record_trade(trade);
        }
        let ingest = self.series.ingest_live(trade);
        self.publish_tape_price_step();
        self.apply_series_effects(ingest.backfilled.map(SeriesEffect::BackfillIndicators));
        for index in ingest.closed {
            let closed = self.series_read().footprint_bar(index);
            closed_observer(
                self,
                &closed.bar,
                closed.poc,
                self.series.history_prefix.len() + index,
            );
            self.indicator_worker
                .send(IndicatorCommand::BarClosed(closed));
        }
    }

    /// Hand the indicators the forming bar as it stands now.
    ///
    /// Sent once per drain that took in live trades — see
    /// [`Self::ingest_live_trade_observed`] for why it is not sent per trade.
    pub fn publish_partial(&mut self) {
        let partial = self.series_read().partial_footprint_bar();
        self.indicator_worker
            .send(IndicatorCommand::PartialUpdated { partial });
    }
}

/// The pane as the indicator registry attaches to and removes from it.
impl<T: WorkerThreads, F: PaneFlow> quantick_chart::indicator_registry::IndicatorHost
    for PaneCore<T, F>
{
    fn pane_id(&self) -> u64 {
        self.id
    }
    fn add(&mut self, source: IndicatorSource) -> SlotId {
        self.add_indicator(source)
    }
    fn remove(&mut self, slot: SlotId) {
        // Render-side removal precedes the worker command; in-flight events
        // for a removed slot are discarded by the views.
        self.indicators.remove(slot);
        self.indicator_worker.send(IndicatorCommand::Remove(slot));
    }
}

impl<T: WorkerThreads, F: FlowLayers> PaneCore<T, F> {
    /// The layer answers — see [`PaneLayerRead`].
    pub fn layer_read(&self) -> PaneLayerRead<'_, F> {
        PaneLayerRead {
            layers: &self.layers,
            orderflow: self.orderflow.as_ref(),
            state: &self.series.state,
            footprint: &self.presentation.footprint,
            style: &self.presentation.candles,
            drawings: &self.drawings,
        }
    }
    /// The layer switches — see [`PaneLayerWrite`].
    pub fn layer_write(&mut self) -> PaneLayerWrite<'_, F> {
        PaneLayerWrite {
            pane: self.id,
            layers: &mut self.layers,
            orderflow: self.orderflow.as_mut(),
            state: &self.series.state,
            presentation: &mut self.presentation,
            drawings: &mut self.drawings,
        }
    }
    /// Switch `layer`, leaving in `out` what only the window can settle.
    pub fn set_layer_visible(&mut self, layer: ChartLayer, on: bool, out: &mut LayerActions) {
        quantick_layers::set_visible(&mut self.layer_write(), layer, on, out);
    }
    pub fn layer_visible(&self, layer: ChartLayer, style: &ChartStyle) -> bool {
        self.layer_read().visible(layer, style)
    }
    pub fn layer_blocked(&self, layer: ChartLayer, feed: FeedCapabilities) -> Option<LayerBlock> {
        self.layer_read().blocked(layer, feed)
    }

    /// Where the display day turns in `slots`, or `None` with the separator
    /// off. The bar before the first visible one seeds the comparison, so a
    /// day that opens on the leftmost bar is still marked. The forming bar
    /// counts: a day is marked the moment its first bar opens. Not on a chart
    /// cut at a day or longer: every bar opens a new day there, and the time
    /// labels already write the dates.
    pub fn day_turns(
        &self,
        slots: Range<usize>,
        style: &ChartStyle,
        tz: TzOffset,
    ) -> Option<Vec<DayTurn>> {
        let days_on = self.layer_visible(ChartLayer::DaySeparator, style)
            && self
                .series
                .state
                .spec()
                .time_interval_ms()
                .is_none_or(|ms| ms < DAY_MS);
        if !days_on {
            return None;
        }
        let series = self.series.read(&self.spec);
        let slots = slots.start.saturating_sub(1)..slots.end;
        let starts = day_starts(
            slots.filter_map(|slot| Some((slot, series.slot_open_time(slot)?))),
            tz,
        );
        let turns = starts
            .into_iter()
            .map(|(slot, date)| DayTurn { slot, date });
        Some(turns.collect())
    }

    /// The tape's two modes, `(tape_only, native_tape)`: tape only hides the
    /// candles, the native tape fits the shared price axis beside them or alone.
    pub fn tape_modes(&self) -> (bool, bool) {
        self.orderflow.as_ref().map_or((false, false), |view| {
            let config = view.config();
            (config.shows_tape_alone(), config.native_tape())
        })
    }

    /// What each sub-pane asks of the pane's height, top to bottom: nothing beside no
    /// candles, so the tape alone takes it all. Each keeps its own size for their return.
    pub fn pane_sizing<'a>(&self, buffer: &'a mut [PaneSizing; MAX_PANES]) -> &'a [PaneSizing] {
        if self.tape_modes().0 {
            return &[];
        }
        self.indicators.pane_sizing(buffer)
    }

    /// Fit the pane's price axis to its newest bar before the frame is laid out,
    /// while it has shown no price yet ([`PriceView::open_gutter`]).
    pub fn open_gutter(&mut self) {
        let series = self.series.read(&self.spec);
        let last = series.closed_bar(series.closed_slots().saturating_sub(1));
        let newest = self.series.state.partial().or(last).cloned();
        let side = self.axis_side();
        self.price_view_mut(side).open_gutter(newest.as_ref());
    }

    /// The side the pane's price axis is of where no pointer names one: the
    /// trail while it is shown, else the tape.
    #[must_use]
    pub fn axis_side(&self) -> LaneSide {
        if self.tape_modes().0 {
            LaneSide::Tape
        } else {
            LaneSide::Trail
        }
    }

    /// The side this frame's order gestures price on: the one the primary
    /// button went down on until its release is read, `held` on that frame
    /// too, else the one `under` the pointer.
    pub fn order_side(&mut self, under: Option<LaneSide>, pressed: bool, held: bool) -> LaneSide {
        if pressed {
            self.order_press = under;
        } else if !held {
            self.order_press = None;
        }
        self.hand_side(under)
    }

    /// The side [`Self::order_side`] last answered, for a hand now over `under`:
    /// a drag keeps the side it started on past the seam.
    #[must_use]
    pub fn hand_side(&self, under: Option<LaneSide>) -> LaneSide {
        (self.order_press.or(under)).unwrap_or_else(|| self.axis_side())
    }

    /// Whether the hand panned the pane since this last said so. A frame with
    /// a press waits: it sends the price the trader read before it.
    pub fn take_pan(&mut self, pressed: bool) -> bool {
        !pressed && std::mem::take(&mut self.hand_panned)
    }

    /// The candle view on screen: the stored one, or on a tape-only pane the
    /// live edge, a copy, so the stored one waits for the candles untouched.
    pub fn shown_viewport(&self) -> Viewport {
        let mut view = self.model.viewport;
        if self.tape_modes().0 {
            view.snap_to_live();
        }
        view
    }

    /// Width reserved for the live strip this frame. The aggression histogram runs on the trade
    /// stream every source provides (replay included), so without book data the strip degrades to
    /// that histogram alone. No tape, or the tape alone, has no strip: it is the trail's (§11).
    pub fn live_strip_width(&self, capabilities: FeedCapabilities) -> f32 {
        // Both halves of the strip come from the source: resting depth and the aggressions landing
        // into it. A source producing neither fills none of it, and the band would be an empty rect
        // narrowing the candles for good. Passed in rather than cached on the pane, for the reason
        // `layer_blocked` states: the running feed is resolved once per frame by the caller, and a
        // copy here would be one more thing to keep in step when MetaTrader narrows its
        // capabilities mid-session.
        let beside = self.beside_strip_width(capabilities);
        if self.tape_modes().0 { 0.0 } else { beside }
    }

    /// The strip the trail carries beside the tape in either view: tape only measures the
    /// beside view it returns to with it.
    pub fn beside_strip_width(&self, capabilities: FeedCapabilities) -> f32 {
        let (layer, facts) = (
            ChartLayer::LiveStrip,
            self.layer_read().facts(Some(capabilities)),
        );
        if LayerState::effective(layer, self.layers.requested(layer), facts) {
            LIVE_STRIP_WIDTH_PX
        } else {
            0.0
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl<T: WorkerThreads, F: PaneFlow> PaneCore<T, F> {
    /// [`Self::ingest_live_trade_observed`], with nobody listening.
    pub fn ingest_live_trade(&mut self, trade: &Trade) {
        self.ingest_live_trade_observed(trade, &mut |_, _, _, _| {});
    }

    /// Put `bars` in front of the trade-derived series, or take the prefix
    /// away when they are empty.
    ///
    /// Everything anchored to a bar index moves with the change, exactly as a
    /// trade-history prepend moves it: the viewport keeps its right edge, the
    /// drawings keep their bars, the indicator columns keep their candles
    /// until the rebuild lands. Returns whether anything changed.
    pub fn install_history_prefix(&mut self, bars: Vec<Bar>) -> bool {
        self.install_venue_history(bars, None, false, None)
    }

    pub fn hold_history_publication(&mut self, held: bool) {
        self.history_worker.held = held;
    }

    /// Make this pane's rebuild read as failed until a retry.
    pub fn fail_history_publication(&mut self) {
        self.history_worker.fail = true;
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
pub(crate) mod tests;
