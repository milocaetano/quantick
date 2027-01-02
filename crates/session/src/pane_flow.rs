//! The order-flow pane's headless core: the heatmap config and its one
//! commit door, the book worker's commands and publications, the tape's
//! clocks and memories, the bubble look and the live lane's navigation.
//!
//! Contract: every config write goes through [`OrderflowPane::edit_config`]
//! (a setting) or the gesture doors (navigation), which send the worker the
//! result; readers named `cached_*` never wake the worker. Owner: this crate.
//! The worker arrives started on the host's threads `T`, and the presets
//! document arrives read; the egui painters are app's `OrderflowView`.
use std::cell::RefCell;

use quantick_backpressure::progress::ProgressSnapshot;
use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::flow_geometry::FlowWindow;
use quantick_chart::price_axis_fit::window_slices;
use quantick_chart::{connection_state::Link, state::ChartState};
use quantick_engine::{Bar, Trade};
use quantick_orderbook::DepthEvent;
use quantick_orderflow::book_worker::commit::{CaptureGrouping, ConfigCommit, GroupingStep};
use quantick_orderflow::book_worker::{BookCommand, BookWorker};
use quantick_orderflow::engine::{BookPublished, OrderflowHealth, VisibleOrderflow};
use quantick_orderflow::pane_tape::PaneTape;
use quantick_orderflow::projection::flow_tape::{FlowSession, FlowThread};
use quantick_orderflow::projection::{RebuildThread, TapeRebuilds};
use quantick_orderflow::{
    BubbleScaleTarget, HeatColours, HeatmapConfig, LaneSide, LaneView, LaneWindow, LiveLaneStyle,
    lane_window_pick, reserved_span_ms,
};
use quantick_stores::StoreError;
use quantick_stores::bubble_asset_store::{AssetBinding, SaveSwitch};
use quantick_stores::bubble_assets::AssetBubbles;
use quantick_stores::bubble_look::{BubbleLook, LoadedPresets};
use quantick_stores::bubble_presets::BubblePresetFile;
use rust_decimal::Decimal;

mod bar_book;
mod doors;
mod frame;
mod hidden;
mod outgoing;
mod panel;
mod revive;
mod sides;
pub use panel::PanelEdit;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests;

/// Borrowed chart timeline for one order-flow projection request; the boundary revision sits beside
/// the exact bar slice so a new timeline never pairs with an old cache identity.
#[derive(Clone, Copy)]
pub struct VisibleBarTimeline<'a> {
    revision: u64,
    first_bar_index: usize,
    /// The most slots a window of the view's zoom spans
    /// ([`FlowWindow::zoom_slots`]); zero when no window says.
    zoom_slots: usize,
    closed: &'a [Bar],
    partial: Option<&'a Bar>,
    /// Where the bar after the last one opens, none past the newest.
    next_open_ms: Option<i64>,
}

impl<'a> VisibleBarTimeline<'a> {
    #[must_use]
    pub fn new(
        revision: u64,
        first_bar_index: usize,
        closed: &'a [Bar],
        partial: Option<&'a Bar>,
    ) -> Self {
        Self {
            revision,
            first_bar_index,
            zoom_slots: 0,
            closed,
            partial,
            next_open_ms: None,
        }
    }

    /// The bars `window` projects ([`FlowWindow::projected`]) of the venue
    /// prefix, closed bars and forming bar in `series`, at `revision`.
    #[must_use]
    pub fn of_window(
        revision: u64,
        window: &FlowWindow,
        series: (&'a [Bar], &'a [Bar], Option<&'a Bar>),
    ) -> Self {
        let (_, closed, partial) = window_slices(series, window.projected);
        let end = window.projected.1;
        let (_, after, forming) = window_slices(series, (end, end + 1));
        Self {
            zoom_slots: window.zoom_slots,
            next_open_ms: after.first().or(forming).map(|bar| bar.open_time),
            ..Self::new(revision, window.first_state_slot, closed, partial)
        }
    }

    /// The closed bars, the last one up to the next one's open, as every bar
    /// before it: a bar keeps its heat when the view's edge crosses it. A next
    /// bar that opens no later, a late print's, leaves the last its own close.
    fn closed_bars(&self) -> Vec<Bar> {
        let mut closed = self.closed.to_vec();
        if let (Some(last), Some(next_ms)) = (closed.last_mut(), self.next_open_ms)
            && next_ms > last.open_time
        {
            last.close_time = next_ms;
        }
        closed
    }
}

/// The live lane's band and the instant it runs to, read together from one frame's published book -
/// see [`OrderflowPane::live_lane`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveLane {
    /// Width of the band, in pixels, taken off the chart's right edge.
    pub width_px: f32,
    /// Exchange timestamp at the band's right edge: the live edge.
    pub end_ms: i64,
}

/// Declares the pane's state: crate-private, except the fields app's tape wiring
/// tests still read, which `test-support` opens.
macro_rules! orderflow_pane {
    ($vis:vis) => {
        /// The order-flow pane's state and doors, on the host's threads `T`.
        pub struct OrderflowPane<T: WorkerThreads> {
            /// The panel that edits this pane's settings.
            pub settings_panel: quantick_workspace::orderflow_panel::OrderFlowPanel,
            pub(crate) flow_execution: FlowSession<FlowThread<T>>,
            pub(crate) flow_paint: RefCell<quantick_chart::flow_execution::FlowPaintState>,
            pub(crate) symbol: String,
            /// UI mirror of the engine configuration. The engine owns
            /// `price_grouping` (auto-base can rewrite it); the mirror adopts
            /// engine changes through [`OrderflowPane::sync_published`].
            $vis config: HeatmapConfig,
            /// The profile the app config reads this asset in, for the trader
            /// who chose no colours.
            pub(crate) declared_heat: quantick_orderflow::HeatProfile,
            /// The book thread: commands in, publications out.
            $vis worker: BookWorker,
            pub(crate) revival: revive::Revival,
            $vis published: BookPublished,
            /// The capture bucket the engine chose last, a change staged until
            /// the feed answers, and the panel's draft of it.
            pub(crate) capture_grouping: CaptureGrouping,
            /// The `(step, reference_price)` pair last sent to the engine, so the
            /// per-trade path sends one command per change. Both halves are in
            /// the key: keying on the step alone would swallow the first
            /// magnitude a chart learns whenever the grid settled first.
            pub(crate) last_tape_price_grid: Option<(Decimal, Option<Decimal>)>,
            /// The bubble look on screen: its presets, the asset it is kept for
            /// and what launch hooks hold over it.
            $vis look: BubbleLook,
            /// Scripted tape starvation: prints stop reaching the tape this many
            /// milliseconds after the first one, while the book keeps arriving.
            /// `None` — always, outside a capture run — feeds the tape every print.
            pub(crate) starve_tape_after_ms: Option<i64>,
            /// Instant of the first print this pane ever saw, the starvation
            /// clock's zero. Read only when the hook above is set.
            pub(crate) first_print_ms: Option<i64>,
            /// The clock last placed on this pane was a replay's.
            replayed: bool,
            /// The volume-dot rungs in use, held through an autoscale wobble.
            $vis dot_rungs: quantick_orderflow::DotRungMemory,
            /// The lane's market clock and the prints drawn before the worker
            /// publishes them.
            pub(crate) pane_tape: PaneTape,
            $vis tape_dots: RefCell<quantick_orderflow::projection::TapeDotMemory>,
            /// The tape's reconciliations too large for a frame, run beside it.
            pub(crate) tape_rebuilds: RefCell<TapeRebuilds<RebuildThread<T>>>,
            /// Where the tape's right edge is held.
            pub(crate) tape_end: quantick_orderflow::tape_view::TapeEnd,
            /// Counts its moves by the trader or a call, not by retention.
            pub(crate) tape_end_moves: u32,
            pub(crate) past_heat: RefCell<quantick_orderflow::projection::PlacedPastHeat>,
            /// The tape's last dots, carried while a held tape moves.
            pub(crate) tape_motion: RefCell<quantick_orderflow::projection::MovingTape>,
            /// The tape a change of look replaced, until the new one is there.
            pub(crate) outgoing: Option<outgoing::Replaced>,
            /// The style the tape was last painted in.
            pub(crate) tape_style: RefCell<Option<quantick_orderflow::config::theme::OrderflowRenderStyle>>,
            /// This frame's bubbles as the depth pass placed them, kept for its
            /// bubble pass, under the addresses of the frames they were placed for.
            pub(crate) placed: RefCell<Option<([usize; 2], quantick_chart::flow_scene::bubbles::PaintedBubbles)>>,
            /// The price axis the last depth pass painted the book on, so the
            /// pointer reads its rows where they were painted.
            pub(crate) painted_axis: std::cell::Cell<Option<(f64, f64)>>,
            /// What the candles' half keeps on screen until its replacement is there.
            pub(crate) kept: quantick_orderflow::kept_screen::KeptScreen,
            /// The same for the tape's half, once it has a frame of its own.
            pub(crate) kept_tape: quantick_orderflow::kept_screen::KeptTape,
            /// The frame this paint draws the tape's half from, when the
            /// candles' half is drawn from another.
            pub(crate) tape_frame: Option<std::sync::Arc<VisibleOrderflow>>,
            /// Whether each side showed depth-only marks last frame.
            pub(crate) depth_only_zoom: quantick_chart::flow_scene::liquidity_events::DepthOnlyZoom,
            /// How far the best bid and ask lines have faded in.
            pub(crate) bbo_fade: quantick_chart::flow_scene::bbo_lines::BboFade,
            /// The colours the current book's strip had last frame.
            pub(crate) strip_glide: quantick_chart::flow_scene::strip_glide::StripGlide,
            /// The lane divider's drag in progress, from press to release.
            pub(crate) lane_drag: Option<quantick_orderflow::LaneDividerDrag>,
            /// The live strip's width left of the divider, as the pane's last
            /// frame carved it.
            pub trail_strip_px: f32,
            /// Each side's own rectangle, as the pane's last frame split it.
            pub sides: quantick_chart::pane_split::PaneSides,
            /// The venue bars before the first state bar, as the pane's last
            /// frame counted them: no book was recorded under them.
            pub prefix_len: usize,
            pub(crate) stage_timings: RefCell<quantick_orderflow::frame_stages::FrameStageTimings>,
            /// `(from_ms, to_ms)` of the tab's feed gaps, which the tape marks.
            pub(crate) feed_gaps: Vec<(i64, i64)>,
        }
    };
}
#[cfg(not(any(test, feature = "test-support")))]
orderflow_pane!(pub(crate));
#[cfg(any(test, feature = "test-support"))]
orderflow_pane!(pub);

impl<T: WorkerThreads> OrderflowPane<T> {
    /// A pane for `symbol` on a started `worker`, opening on the active
    /// preset of the `presets` document: the record of how the tape should
    /// look, so the chart opens on it instead of the compiled defaults.
    #[must_use]
    pub fn new(symbol: impl Into<String>, worker: BookWorker, presets: LoadedPresets) -> Self {
        let mut config = HeatmapConfig::default();
        let look = BubbleLook::open(presets, &mut config);
        let base_grouping = config.price_grouping;
        Self {
            flow_execution: Default::default(),
            flow_paint: Default::default(),
            worker,
            revival: Default::default(),
            symbol: symbol.into(),
            declared_heat: config.heat_profile,
            config,
            settings_panel: Default::default(),
            published: BookPublished::initial(),
            capture_grouping: CaptureGrouping::new(base_grouping),
            last_tape_price_grid: None,
            look,
            starve_tape_after_ms: None,
            first_print_ms: None,
            replayed: false,
            dot_rungs: Default::default(),
            pane_tape: PaneTape::default(),
            tape_dots: Default::default(),
            tape_rebuilds: Default::default(),
            tape_end: Default::default(),
            tape_end_moves: 0,
            past_heat: Default::default(),
            tape_motion: Default::default(),
            outgoing: None,
            tape_style: Default::default(),
            placed: Default::default(),
            painted_axis: Default::default(),
            kept: Default::default(),
            kept_tape: Default::default(),
            tape_frame: None,
            depth_only_zoom: Default::default(),
            bbo_fade: Default::default(),
            strip_glide: Default::default(),
            lane_drag: None,
            trail_strip_px: 0.0,
            sides: Default::default(),
            prefix_len: 0,
            stage_timings: Default::default(),
            feed_gaps: Vec::new(),
        }
    }

    /// The book publication this frame mirrors, for the painters. It does not synchronize with the
    /// worker, so a control capture reads the frame the user saw and one scope cannot advance
    /// another underneath it.
    #[must_use]
    pub fn published(&self) -> &BookPublished {
        &self.published
    }

    /// The bubble look on screen, for the panel and the painters.
    #[must_use]
    pub fn look(&self) -> &BubbleLook {
        &self.look
    }

    /// The frame the chart most recently painted ([`PaneTape::drawn`]), the
    /// candles' where the tape has one of its own.
    #[must_use]
    pub fn drawn_frame(&self) -> Option<&std::sync::Arc<VisibleOrderflow>> {
        let published = self.published.frame_of(LaneSide::Trail);
        (self.pane_tape).drawn(published.or_else(|| self.kept.standing_in()))
    }

    /// The tape's memories the bubble painter places prints through: its
    /// dots, live and held, and its rebuilds, shared with [`Self::project_visible`].
    #[must_use]
    pub fn tape_memories(&self) -> TapeMemories<'_, T> {
        (&self.tape_dots, &self.tape_rebuilds)
    }
    /// The live lane's right edge as the last application frame published it, under the no-sync
    /// contract of [`Self::published`]. `None` when no flow layer is drawn: a chart
    /// with no lane has no edge to report.
    #[must_use]
    pub fn cached_live_end_ms(&self) -> Option<i64> {
        self.pane_tape
            .live_end_ms(self.config.native_tape(), self.published.live_end_ms)
    }

    /// The rungs and scales of the last published volume-dots frame.
    pub fn dot_scale(&self) -> Option<&quantick_orderflow::DotScale> {
        (self.tape_frame.as_ref())
            .or(self.pane_tape.frame())
            .or(self.published.frame.as_ref())?
            .volume_dots
            .as_ref()
    }

    /// Where the last published tape traded, `(low, high)`.
    #[must_use]
    pub fn tape_price_range(&self) -> Option<(f64, f64)> {
        let held_past = self
            .tape_end
            .past_ms()
            .and(self.last_past().map(|past| &**past));
        self.pane_tape.price_range(
            &self.config,
            held_past,
            self.last_frame().map(|frame| &**frame),
            |now_ms, window_ms| {
                self.tape_rebuilds
                    .borrow()
                    .price_range(&self.tape_dots.borrow(), now_ms, window_ms)
            },
        )
    }

    /// The heatmap setup this chart is drawing with, for a control capture.
    #[must_use]
    pub fn cached_config(&self) -> &HeatmapConfig {
        &self.config
    }

    /// Pull the newest worker snapshot into this frame's mirror. Cheap: one
    /// mutex lock and a small clone (frames are shared through `Arc`).
    pub fn sync_published(&mut self) {
        self.revive_worker();
        self.published = self.pane_tape.admit(self.worker.publication());
        // As for trades: a recording's arrival latency is not known.
        if self.replayed {
            self.published.health.arrival_latency_ms = None;
        }
        self.show_fallen_worker();
        let base = self.published.base_price_grouping;
        self.capture_grouping.adopt(base, &mut self.config);
    }

    /// The capture bucket, taking whatever the engine has published since the last look.
    /// The UI mirror can lag while its consumers are hidden. Reading through here keeps
    /// profile and footprint rows from depending on a diagnostics log having run.
    pub fn capture_grouping_now(&mut self) -> Decimal {
        self.revive_worker();
        let base = self.worker.published_base_grouping();
        // The mirror adopts the same base as every drawing consumer.
        self.published.base_price_grouping = base;
        self.capture_grouping.adopt(base, &mut self.config);
        base
    }

    /// Whether L2 depth capture is recording. Says nothing about whether the
    /// map is on screen — see [`depth_visible`](Self::depth_visible).
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// Whether the depth map is drawn on the candles: recording *and* not
    /// hidden.
    #[must_use]
    pub fn depth_visible(&self) -> bool {
        self.config.depth_visible()
    }

    /// Squeeze the frame's bubble budget through the field the projection reads. The scripted way
    /// to reach a folded frame, which needs a tape dense enough to exhaust the budget and so cannot
    /// otherwise be arranged.
    #[cfg(any(feature = "harness", feature = "test-support", test))]
    pub fn set_primitive_budget(&mut self, budget: usize) {
        if budget == 0 || self.config.max_aggression_primitives == budget {
            return;
        }
        let before = self.config.clone();
        self.config.max_aggression_primitives = budget;
        self.commit_config_changes(before);
    }

    /// One write to the lane's switches, committed if it moved anything.
    pub fn edit_lane(&mut self, edit: impl FnOnce(&mut LiveLaneStyle) -> bool) -> bool {
        let before = self.config.clone();
        let changed = edit(&mut self.config.live_lane);
        if changed {
            self.commit_config_changes(before);
        }
        changed
    }

    /// The view by the side it closes, with the market's hold standing down: the
    /// rail's click. Answers whether it changed.
    pub fn set_lane_fold(&mut self, fold: quantick_orderflow::LaneFold) -> bool {
        self.edit_lane(|lane| lane.set_fold(fold))
    }

    /// One step of the market-closed fold: only a hold that moves is news.
    pub fn observe_market(&mut self, feed: quantick_chart::connection_state::ConnectionState) {
        let next = quantick_chart::market_fold::next_for(&self.config.live_lane, feed);
        let before = (next != self.config.live_lane.market_hold).then(|| self.config.clone());
        self.config.live_lane.market_hold = next;
        before.map(|before| self.apply_config(before));
    }

    /// Stop the tape's window short of the clock while nothing is coming.
    pub fn hold_tape_window(&mut self, spoken: Option<Link>, state: &ChartState) {
        let hold = quantick_chart::market_fold::tape_hold(spoken, state, || {
            self.live_lane_window_ms(state.bars())
        });
        self.pane_tape.set_hold(hold);
    }

    /// Where a hold has stopped this pane's heat while its book goes on arriving.
    pub fn book_held_at_ms(&self) -> Option<i64> {
        use quantick_chart::{connection_state::Book, market_fold::book_held_at};
        let drawn = self.config.depth_visible_anywhere();
        let book = Book::when_drawn(drawn, &self.published.status);
        book_held_at(
            self.pane_tape.window_cap_ms(),
            self.published.live_end_ms,
            book,
        )
    }

    /// The band's width on a canvas this wide, zero when the tape is off. The number the tape
    /// switch reaches the canvas through, and the one [`Self::live_lane`] reports when there is a
    /// live edge to anchor the band on.
    #[must_use]
    pub fn lane_width_px(&self, chart_width: f32) -> f32 {
        self.config.live_lane.resolved_width_px(chart_width)
    }

    /// What the pane's last frame carved and counted: the live strip's
    /// width left of the divider, and the venue bars before the first state bar.
    pub fn set_slice_marks(&mut self, trail_strip_px: f32, prefix_len: usize) {
        (self.trail_strip_px, self.prefix_len) = (trail_strip_px, prefix_len);
    }

    /// The split of this frame's `chart`: every painter and the pointer put
    /// each side in its own rectangle, and the tape's dots are sized on its
    /// own height.
    pub fn set_sides(
        &mut self,
        sides: quantick_chart::pane_split::PaneSides,
        chart: quantick_chart::flow_geometry::FlowRect,
    ) {
        self.sides = sides;
        let tape = sides.seam(chart).map(|_| sides.plot(chart).height());
        self.dot_rungs.set_tape_height(tape);
    }

    /// State that a surface other than the bubbles (the live strip beside the price axis) reads the
    /// aggression clusters this frame. The pane says it every frame from the layer it owns; with
    /// the bubbles hidden and the strip shown it keeps prints retained and projected, so a live
    /// surface nobody switched off does not blank.
    pub fn set_projection_demand(&mut self, wanted: bool) {
        if self.config.projection_demand == wanted {
            return;
        }
        let before = self.config.clone();
        self.config.projection_demand = wanted;
        self.commit_config_changes(before);
    }

    /// State the heat profile the pane's asset reads in, from the app config's
    /// `symbol_heat_profiles`, which the colours the trader chose outrank.
    /// The tab says it every frame; only a change reaches the book worker.
    pub fn set_heat_profile(&mut self, profile: quantick_orderflow::HeatProfile) {
        if self.declared_heat == profile {
            return;
        }
        self.declared_heat = profile;
        self.apply_config(self.config.clone());
    }

    /// The profile in force: the colours chosen for the asset, else the
    /// declared one, whatever a draft or a worn look carried in.
    fn resolve_heat_profile(&mut self) {
        let chosen = self.config.heat_colours.map(HeatColours::profile);
        self.config.heat_profile = chosen.unwrap_or(self.declared_heat);
    }

    /// Latest exchange timestamp for which live book state is known, while the
    /// map is on screen. Marks the live edge inside the forming bar's lane.
    #[must_use]
    pub fn live_end_ms(&mut self) -> Option<i64> {
        // Any flow layer, not the depth map: this instant anchors the tape, and asking the map made
        // the tape a hostage of L2 (both maps off deleted the band; a feed with no book never had
        // one). Each pane answers for its own canvas; the tape for its own existence.
        if !self.config.any_layer_enabled() {
            return None;
        }
        self.sync_published();
        self.cached_live_end_ms()
    }

    /// The live lane as the chart needs it: how wide its band is, and the instant its right edge
    /// stands for. The candles own everything left of the band and the lane owns it whatever they
    /// do, so panning or zooming never moves the tape and the newest prints stay on screen.
    ///
    /// One call because it is one look at the published book; two reads would send the render
    /// thread back through the worker's mutex for a number it already had. `None` when there is no
    /// live edge, i.e. this chart has no lane.
    #[must_use]
    pub fn live_lane(&mut self, chart_width: f32) -> Option<LiveLane> {
        let end_ms = self.tape_end.end_ms(self.live_end_ms()?);
        Some(LiveLane {
            width_px: self.lane_width_px(chart_width),
            end_ms,
        })
    }

    /// Widen or narrow the lane by a pixel drag on its divider. Dragging left
    /// (negative `delta_px`) gives the tape more room, at the expense of the
    /// history beside it; near either edge that side closes
    /// ([`HeatmapConfig::drag_lane_divider`]).
    pub fn resize_live_lane(&mut self, delta_px: f32, chart_width: f32) {
        let before = self.config.clone();
        let moved = self
            .config
            .drag_lane_divider(&mut self.lane_drag, delta_px, chart_width);
        // The width is navigation; a view is a setting.
        if moved {
            self.commit_config_changes(before);
        } else {
            self.apply_config(before);
        }
    }

    /// The divider let go, or taken again: a close only shown is written, once.
    pub fn release_lane_drag(&mut self) {
        if self.lane_drag.take().is_some() {
            self.edit_lane(LiveLaneStyle::release_drag_close);
        }
    }

    /// Zoom the lane's time window by a multiplicative factor: `> 1` shows less market time in the
    /// same band (prints run faster and further apart), `< 1` shows more. The gesture speaks
    /// whichever language the window is in (zoom while following the bars, milliseconds while
    /// pinned) and never switches it: dragging a pinned tape gives a different pinned tape.
    pub fn zoom_live_lane(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let before = self.config.clone();
        self.config.zoom_lane_window(factor);
        self.apply_config(before);
    }

    /// The tape's window back to its setting: navigation undone, the asset untouched.
    pub fn reset_live_lane_window(&mut self) {
        self.navigate_live_lane_window(self.lane_window_setting());
    }

    /// The window a call names: filed as the asset's under the selector's own rule
    /// ([`lane_window_pick`]), or navigation, as the wheel's.
    pub fn move_live_lane_window(&mut self, window: LaneWindow, file: bool) {
        if !file {
            return self.navigate_live_lane_window(window);
        }
        let shown = self.live_lane_window();
        if let Some(window) = lane_window_pick(shown, self.lane_window_setting(), window) {
            self.set_live_lane_window(window);
        }
    }

    /// How much market time the tape shows, and in which language it was
    /// asked for.
    #[must_use]
    pub fn live_lane_window(&self) -> LaneWindow {
        self.config.live_lane.window
    }

    /// The tape's window as the asset files it.
    #[must_use]
    pub fn lane_window_setting(&self) -> LaneWindow {
        self.look.lane_window_setting()
    }

    /// Choose how the tape's window is decided: a preset, a custom duration,
    /// or back to following the bars. A setting of the asset on screen, even
    /// when the wheel already shows that window.
    pub fn set_live_lane_window(&mut self, window: LaneWindow) {
        self.navigate_live_lane_window(window);
        self.look.note_lane_set(&self.config);
    }

    /// Show `view`, from any view, through the one write the header's
    /// switches and their keys share. Answers whether it changed.
    pub fn set_lane_view(&mut self, view: LaneView) -> bool {
        self.edit_lane(|lane| lane.set_view(view))
    }

    /// FLOW's execution is running, so its opening-scale preference applies.
    #[must_use]
    pub fn flow_execution_active(&self) -> bool {
        FlowSession::<FlowThread<T>>::active(self.flow_config())
    }

    #[must_use]
    pub fn ignore_flow_opening(&self) -> bool {
        self.flow_execution.ignore_opening()
    }

    /// Answers whether it changed; a change marks the asset edited.
    pub fn set_ignore_flow_opening(&mut self, ignore: bool) -> bool {
        let changed = self.flow_execution.set_ignore_opening(ignore);
        if changed {
            self.look.note_edit();
        }
        changed
    }

    /// Move the tape's window as the wheel does: the view, not the asset.
    pub fn navigate_live_lane_window(&mut self, window: LaneWindow) {
        let before = self.config.clone();
        self.config.live_lane.window = window;
        self.config.live_lane.window.sanitize();
        self.apply_config(before);
    }

    /// Hold what a launch hook asks for this run ([`RunHold`]); never filed.
    #[cfg(any(feature = "harness", feature = "test-support", test))]
    pub fn hold_for_run(
        &mut self,
        hold: impl FnOnce(&mut quantick_stores::bubble_asset_store::RunHold),
    ) {
        let before = self.config.clone();
        self.look.hold_for_run(hold, &mut self.config);
        self.apply_config(before);
    }

    /// Market time the lane is showing right now, in milliseconds — the label
    /// under it, and the only readout of what the zoom is worth.
    #[must_use]
    pub fn live_lane_window_ms(&self, closed: &[Bar]) -> i64 {
        self.config.lane_window_ms(reserved_span_ms(closed))
    }

    /// How old the newest aggression on the tape is, against the instant the lane's right edge
    /// stands for. The edge follows the newer of the book clock and the print clock, but only the
    /// print clock places bubbles, so when the book runs ahead every bubble is drawn this far left
    /// of the edge and past the lane's window none is drawn. The axis says so rather than letting
    /// an empty tape read as a market that stopped trading. `None` also when no pane draws the
    /// bubbles.
    #[must_use]
    pub fn tape_age(&self) -> Option<quantick_orderflow::TapeAge> {
        // Asked only when a pane still draws the bubbles: a tape showing liquidity with its bubbles
        // deliberately off has no missing marks to explain.
        if !self.config.aggressions_visible_anywhere() {
            return None;
        }
        self.published.health.tape_age
    }

    /// Reset market-specific history while preserving visual/retention
    /// settings. Capture deliberately returns to off; the app starts a fresh
    /// provider task only after the new feed handle is installed.
    pub fn reset_for_symbol(&mut self, symbol: impl Into<String>) {
        self.reset_flow_executions();
        self.kept
            .clear(quantick_orderflow::kept_screen::Cleared::AnotherMarket);
        self.kept_tape = Default::default();
        self.tape_frame = None;
        self.tape_motion.get_mut().clear();
        self.symbol = symbol.into();
        self.pane_tape.reset_clock();
        self.revival = Default::default();
        self.config.enabled = false;
        // A hold and a hand's stand-down are about the market being left. Here and not
        // in a preset's `apply_to`, which keeps them: a look chosen mid-spell is no
        // new market. Through the door, as the worker lays its frames out by it.
        let before = self.config.clone();
        self.config.live_lane.market_hold = Default::default();
        self.apply_config(before);
        self.capture_grouping.forget_staged();
        // The send-once cache is keyed on what was sent, so a new market printing on the same grid
        // would be suppressed, and a grid the engine refused after a manual bucket would never be
        // re-offered.
        self.last_tape_price_grid = None;
        self.published = BookPublished::initial();
        self.pane_tape.pending_mut().clear_opening_bursts();
        // The starvation clock is per market, like the history it starves; carrying the old zero
        // across would open the new symbol on an already-dead tape.
        self.first_print_ms = None;
        self.worker
            .send(BookCommand::ResetForSymbol(self.symbol.clone()));
        self.reset_pending_tape();
    }

    /// Commit a capture toggle only after its feed command was accepted.
    pub fn set_enabled(&mut self, enabled: bool, generation_floor: u64) {
        if self.config.enabled == enabled {
            return;
        }
        self.config.enabled = enabled;
        self.worker.send(BookCommand::SetEnabled {
            enabled,
            generation_floor,
        });
    }

    /// Mark the existing generation discontinuous before the feed is restarted.
    pub fn prepare_restart(&mut self, generation_floor: u64, reason: &'static str) {
        self.worker.send(BookCommand::PrepareRestart {
            generation_floor,
            reason,
        });
    }

    /// Commit a staged base-grouping change only after the feed accepted its
    /// restart command. Until this point the old history and capture remain
    /// fully usable.
    pub fn accept_capture_grouping_restart(&mut self, generation_floor: u64) {
        match self.capture_grouping.accept(&self.config) {
            Some(grouping) => self.worker.send(BookCommand::AcceptGroupingRestart {
                grouping,
                generation_floor,
            }),
            None => self.prepare_restart(generation_floor, "configuration_restart"),
        }
    }

    /// Roll back a staged base-grouping change when the feed command could not
    /// be queued. The engine never saw the change, so only the mirror moves.
    pub fn reject_capture_grouping_restart(&mut self, reason: &'static str) {
        let Some((previous, requested)) = self.capture_grouping.reject(&mut self.config) else {
            return;
        };
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HEATMAP_GROUPING_ROLLED_BACK",
            symbol = self.symbol.as_str(),
            previous_grouping = %previous,
            requested_grouping = %requested,
            reason,
            action = "keep_existing_capture_and_history",
            "base grouping change was rolled back because capture restart was not queued"
        );
    }

    /// Record a backfill's prints for the aggression overlay, in one worker command: the
    /// worker publishes them on its next rebuild, so a day of history never sits in the
    /// same-frame overlay the live prints use.
    pub fn record_history(&mut self, trades: &[Trade]) {
        if !self.config.records_prints() || trades.is_empty() {
            return;
        }
        self.revive_worker();
        let pending = self.pane_tape.pending_mut();
        for trade in trades {
            pending.observe_opening_burst(trade.timestamp_ms);
        }
        self.worker
            .send(BookCommand::HistoryTrades(trades.to_vec()));
    }

    /// Record a factual aggregate trade for the aggression overlay.
    pub fn record_trade(&mut self, trade: &Trade) {
        if !self.config.records_prints() || self.starved_at(trade.timestamp_ms) {
            return;
        }
        self.revive_worker();
        if !self.config.any_layer_enabled() {
            // Only a script reads it: recorded, never drawn.
            self.worker.send(BookCommand::Trade(trade.clone()));
            return;
        }
        self.pane_tape
            .pending_mut()
            .observe_opening_burst(trade.timestamp_ms);
        if self.config.immediate_tape() {
            // Same-frame tape facts; heavy book history stays on the worker.
            let print = self.pane_tape.record(trade, &self.config);
            if let Some(epoch) = print.opens {
                self.worker.send(BookCommand::ApplyVisualConfig(Box::new(
                    self.config.clone(),
                )));
                self.worker.send(BookCommand::TapeEpoch(epoch));
            }
            self.worker.send(BookCommand::TapeTrade {
                ordinal: print.ordinal,
                trade: trade.clone(),
            });
        } else {
            self.worker.send(BookCommand::Trade(trade.clone()));
        }
    }

    /// Tell the engine the price grid the tape prints on, and the magnitude it prints at. Both,
    /// because a tick alone does not size a row (BTCUSDT's tick is a cent, its rows are dollars); a
    /// chart with no L2 otherwise fell back to raw cents.
    ///
    /// Sent only when the answer changes, which a running GCD makes rare: it only narrows, and the
    /// magnitude freezes at the first print, so a session pays for one regroup rather than one per
    /// trade (this is the per-trade path).
    ///
    /// Deliberately *not* gated on a layer being enabled, unlike
    /// [`record_trade`](Self::record_trade): the grid also sizes the footprint ladder, which needs
    /// right-width rows with the heatmap off.
    pub fn observe_tape_price_grid(&mut self, step: Decimal, reference_price: Option<Decimal>) {
        let grid = (step, reference_price);
        if self.last_tape_price_grid == Some(grid) {
            return;
        }
        self.last_tape_price_grid = Some(grid);
        self.worker.send(BookCommand::TapePriceGrid {
            step,
            reference_price,
        });
    }

    /// Whether the scripted starvation hook is holding this print back. Free when off: the option
    /// is `None` outside a capture run, so a live tape pays one `is_some` per print.
    fn starved_at(&mut self, timestamp_ms: i64) -> bool {
        let Some(after_ms) = self.starve_tape_after_ms else {
            return false;
        };
        let first = *self.first_print_ms.get_or_insert(timestamp_ms);
        timestamp_ms.saturating_sub(first) > after_ms
    }

    /// Stop feeding the tape once the session is `after_ms` old, leaving the book running. The
    /// scripted way to reach a starved tape, a market state (a book that changes while nothing
    /// prints) no setting produces. It withholds prints through the same call the feed uses rather
    /// than forging the caption, so the axis reports the age it genuinely observes. Bars,
    /// indicators and the simulator are fed upstream and untouched, which is the contrast under
    /// test.
    #[cfg(any(feature = "harness", feature = "test-support", test))]
    pub fn set_starve_tape_after_ms(&mut self, after_ms: i64) {
        self.starve_tape_after_ms = Some(after_ms.max(0));
    }

    /// Forward one feed event and its UI observation time to the book thread.
    /// Generation and symbol filtering happen engine-side; only an accepted
    /// timestamped event becomes a latency observation.
    pub fn handle_depth_event_at(&mut self, event: DepthEvent, received_at_ms: i64) {
        // A hidden tab reads no publication, and records all the same.
        self.revive_worker();
        self.worker.send(BookCommand::Depth {
            event,
            received_at_ms,
        });
    }

    pub fn health(&mut self) -> OrderflowHealth {
        self.sync_published();
        self.published.health.clone()
    }

    /// Timestamp of the newest accepted book event, from the frame's mirror. Read-only twin of
    /// [`Self::health`] for callers holding `&self`, like the status bar's tape-age readout.
    #[must_use]
    pub fn last_event_ms(&self) -> Option<i64> {
        self.published.health.last_event_ms
    }

    /// Whether the map is open but not yet (or no longer) backed by a live book, which the app's
    /// loading overlay mirrors. Reads the frame's mirror; which statuses count as a wait is
    /// [`CaptureStatus::is_syncing`]'s call. Visibility-gated: the recorder synchronizing in the
    /// background is not worth a loading overlay.
    #[must_use]
    pub fn is_syncing(&self) -> bool {
        self.config.depth_visible() && self.published.status.is_syncing()
    }

    /// The book as the connection state reads it: off when nobody asked to
    /// see it, unless its worker stays down, which stops the bubbles too.
    #[must_use]
    pub fn connection_book(&self) -> quantick_chart::connection_state::Book {
        let drawn = self.config.depth_visible() || self.revival.gave_up;
        quantick_chart::connection_state::Book::when_drawn(drawn, &self.published.status)
    }

    /// A setting changed: the asset on screen files it at the next frame.
    pub fn commit_config_changes(&mut self, before: HeatmapConfig) -> bool {
        self.resolve_heat_profile();
        self.look.note_config_change(&before, &self.config);
        self.apply_config(before)
    }

    /// A setting changed from outside the panel — a layer switch, a control
    /// call. A write goes through the one door every change takes; returns
    /// whether `edit` changed anything.
    pub fn edit_config(&mut self, edit: impl FnOnce(&mut HeatmapConfig)) -> bool {
        let before = self.config.clone();
        edit(&mut self.config);
        if self.config == before {
            return false;
        }
        self.commit_config_changes(before);
        true
    }

    /// Independent presentation gains on the asset appearance owner. Where a
    /// gain may be set is `quantick_control_handlers::bubble_scale`'s rule;
    /// which gains are admitted is `quantick_orderflow`'s.
    pub fn bubble_display_scale(&self, target: BubbleScaleTarget) -> f32 {
        self.config.bubbles.display_scale.get(target)
    }

    /// The same without a setting: a gesture, or an asset's settings worn.
    fn apply_config(&mut self, before: HeatmapConfig) -> bool {
        self.resolve_heat_profile();
        self.config.sanitize();
        let Some(commit) = ConfigCommit::between(&before, &self.config) else {
            return false;
        };
        if commit.restarts_tape {
            self.restart_tape(&before);
        } else if commit.regroups_tape {
            self.tape_rebuilds
                .get_mut()
                .start_over(self.tape_dots.get_mut());
        }
        // Carried dots stay the answer through a change of the lane's window
        // or the heat's colours alone, else until others are drawn.
        let mut windowed = before.in_colours_of(&self.config);
        windowed.live_lane.window = self.config.live_lane.window;
        if windowed != self.config {
            self.tape_motion.get_mut().restyle();
        }
        self.capture_grouping.take(commit.grouping);
        self.worker.send(BookCommand::ApplyVisualConfig(Box::new(
            self.config.clone(),
        )));
        if let GroupingStep::Now(grouping) = commit.grouping {
            self.worker.send(BookCommand::ApplyGroupingNow(grouping));
        }
        matches!(commit.grouping, GroupingStep::Staged { .. })
    }

    /// The lane's market clock: only the independent tape advances between
    /// market events. Ordinary lanes retain their existing event-anchored
    /// clock, including BTC.
    pub fn lane_now_ms(&self) -> Option<i64> {
        self.pane_tape.lane_now_ms(self.config.native_tape())
    }

    /// The market's clock for every pane config ([`PaneTape::market_now_ms`]).
    pub fn market_now_ms(&self) -> Option<i64> {
        self.pane_tape.market_now_ms()
    }

    /// Advance the lane's clock to the host's monotonic instant
    /// ([`PaneTape::follow_live`]).
    pub fn set_live_clock_at(&mut self, applied_ms: Option<i64>, monotonic_ms: u64) {
        self.replayed = false;
        let native_tape = self.config.native_tape();
        self.pane_tape
            .follow_live(native_tape, applied_ms, monotonic_ms);
    }

    /// Place the lane's clock at the replay's position
    /// ([`PaneTape::follow_replay`]).
    pub fn set_replay_clock_at(
        &mut self,
        position_ms: i64,
        applied_ms: Option<i64>,
        next_unapplied_ms: Option<i64>,
    ) {
        self.replayed = true;
        let native_tape = self.config.native_tape();
        self.pane_tape
            .follow_replay(native_tape, position_ms, applied_ms, next_unapplied_ms);
    }

    /// Every opening burst the source recorded, the published ones folded.
    pub fn recorded_opening_bursts(&self) -> Vec<i64> {
        self.pane_tape
            .opening_bursts(self.published.frame.as_deref())
    }

    /// The worker's progress, for the health summary.
    pub fn worker_progress(&self) -> ProgressSnapshot {
        self.worker.progress()
    }

    pub fn reset_summary_counters(&mut self) {
        self.worker.send(BookCommand::ResetSummaryCounters);
    }

    /// The stored presets, which an asset's declared look names.
    pub fn bubble_presets(&self) -> &BubblePresetFile {
        self.look.presets()
    }

    /// The asset this view's settings belong to, once a tab has bound one.
    pub fn asset(&self) -> Option<&AssetBinding> {
        self.look.asset()
    }

    /// Switch "Save changes for this asset" ([`BubbleLook::set_save_changes`]).
    pub fn set_save_asset_changes(&mut self, on: bool) -> Option<SaveSwitch> {
        self.look.set_save_changes(on)
    }

    /// Another source: the tape goes at once, its held end and the one it
    /// replaces with it, and the worker hears the new epoch.
    pub fn reset_pending_tape(&mut self) {
        *self.past_heat.get_mut() = Default::default();
        self.outgoing = None;
        self.set_tape_end(quantick_orderflow::tape_view::TapeEnd::Live);
        let epoch = self.pane_tape.reset();
        self.forget_tape(epoch);
    }

    pub fn apply_named_preset_with(
        &mut self,
        name: &str,
        appearance: &quantick_appearance::orderflow::OrderflowAppearance,
    ) -> Result<bool, StoreError> {
        let before = self.config.clone();
        let changed = self
            .look
            .apply_named_preset_with(name, &mut self.config, appearance)?;
        if changed {
            self.commit_config_changes(before);
        }
        Ok(changed)
    }

    /// Put `settings` on screen as the asset `binding` names. The flow
    /// pane's candle aggression is the tab's to apply.
    pub fn bind_asset(&mut self, binding: AssetBinding, settings: &AssetBubbles) {
        self.look.bind(binding);
        self.wear_asset(settings, false);
        // A mark the pane carried over is filed for the asset it moved to, only
        // then: filing on every wear would have two tabs overwrite each other.
        if self.config.live_lane.shut_by_drag != settings.look.live_lane.shut_by_drag {
            self.look.note_edit();
        }
    }

    /// The layer mask observes this view's tab ([`BubbleLook::settle_old_tape_fold`]).
    pub fn settle_old_tape_fold(&mut self) -> bool {
        self.look.settle_old_tape_fold(&self.config)
    }

    /// Take the presets another view reloaded, file what this one changed,
    /// then wear what another view filed since ([`BubbleLook::sync`]).
    /// Returns the candle aggression to put on the flow pane when it adopted.
    pub fn sync_asset(&mut self, candle_aggression: bool) -> Option<bool> {
        self.look.asset()?;
        if self.look.take_old_tape_fold(&self.config) {
            self.edit_lane(|lane| lane.set_enabled(false));
        }
        if self.look.take_reloaded_presets() {
            self.follow_declared_look(false);
        }
        let flow_ignore_opening = self.flow_execution.ignore_opening();
        let adopted = self
            .look
            .sync(&self.config, candle_aggression, flow_ignore_opening)?;
        self.wear_asset(&adopted.settings, !adopted.lane_moved);
        Some(adopted.settings.candle_aggression)
    }

    /// Take the presets file `loaded` again ([`BubbleLook::reload`]).
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn reload_presets_from(&mut self, loaded: LoadedPresets) {
        if let Some(worn) = self.look.reload(loaded, &mut self.config) {
            self.wear_asset(&worn.settings, worn.keep_navigation);
        }
    }

    /// Wear the asset's declared look when nobody tuned it
    /// ([`BubbleLook::follow_declared`]).
    fn follow_declared_look(&mut self, reloaded_here: bool) {
        if let Some(worn) = self.look.follow_declared(reloaded_here) {
            self.wear_asset(&worn.settings, worn.keep_navigation);
        }
    }

    /// Put `settings` on screen without counting it as an edit
    /// ([`BubbleLook::wear`]), with the flow pane's opening rule.
    fn wear_asset(&mut self, settings: &AssetBubbles, keep_navigation: bool) {
        let before = self.config.clone();
        self.look.wear(settings, keep_navigation, &mut self.config);
        self.flow_execution
            .set_ignore_opening(settings.flow_ignore_opening);
        self.capture_grouping.follow(self.config.price_grouping);
        self.apply_config(before);
    }
}

/// The tape's memories, as [`OrderflowPane::tape_memories`] lends them.
pub type TapeMemories<'a, T> = (
    &'a RefCell<quantick_orderflow::projection::TapeDotMemory>,
    &'a RefCell<TapeRebuilds<RebuildThread<T>>>,
);

/// Shortcuts and doors for app's controller tests.
#[cfg(any(test, feature = "test-support"))]
impl<T: WorkerThreads> OrderflowPane<T> {
    /// Deterministic shorthand for tests that do not inspect arrival latency.
    pub fn handle_depth_event(&mut self, event: DepthEvent) {
        let received_at_ms = match &event {
            DepthEvent::Snapshot { observed_at_ms, .. } => *observed_at_ms,
            DepthEvent::Update { event_time_ms, .. } => *event_time_ms,
            DepthEvent::Status { .. } => 0,
        };
        self.handle_depth_event_at(event, received_at_ms);
    }

    #[cfg(test)]
    pub fn apply_named_preset(&mut self, name: &str) -> Result<bool, StoreError> {
        self.apply_named_preset_with(
            name,
            &quantick_appearance::ResolvedTheme::bundled_dark().orderflow,
        )
    }

    /// The whole-look pick as the settings picker makes it
    /// ([`BubbleLook::apply_preset`]).
    pub fn apply_preset(&mut self, name: &str) -> bool {
        self.look.apply_preset(name, &mut self.config)
    }

    pub fn stage_capture_grouping_for_test(&mut self, grouping: Decimal) -> bool {
        let before = self.config.clone();
        self.config.price_grouping = grouping;
        self.capture_grouping.follow(grouping);
        self.commit_config_changes(before)
    }

    pub fn base_capture_grouping_for_test(&mut self) -> Decimal {
        self.flush_for_test();
        self.published.base_price_grouping
    }

    /// Wait until the worker has applied and published everything sent so
    /// far, then adopt the result. Makes the async pipeline deterministic in
    /// tests; production code never blocks on the worker.
    pub fn flush_for_test(&mut self) {
        self.worker.flush();
        self.sync_published();
    }
}
