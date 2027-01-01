//! Addressing the tab's panes: the context column's order, the index and
//! side accessors, focus, and the tape the flow pane shows — the panes a
//! layout switch builds and a bar spec change re-cuts — and the panes as the
//! session reads them and installs a prefix into.

use quantick_drawings::{DrawingEffect, DrawingId, DrawingIntent, DrawingTool, Drawings};
use quantick_engine::DealSample;
use quantick_workspace::arrangement::Arrangement;
use std::borrow::{Borrow as _, BorrowMut};

use super::{CanvasCollapseRestore, LegendFold, Tab};
use crate::pane_core::PaneCore;
use crate::pane_layers::FlowLayers;
use crate::pane_stack::{PaneStack, PaneStackMut, TabPane};
use crate::tab_core::TabCore;
use crate::tab_core::deals::{self, DealOutcome, DealRecut, TabDeals};
use crate::tab_quote::market_decimals;
use crate::tab_shell::TabShell;
use quantick_chart::history_publication::HISTORY_WORKER_TRADES;
use quantick_chart::loading::LoadingTask;
use quantick_chart::style::ChartStyle;
use quantick_chart_interaction::pane::PaneSide;
use quantick_chart_interaction::pane_focus::DrawnPanes;
use quantick_drawings::gesture::PaneIndex;
use quantick_engine::bar_selection::SelectionError;
use quantick_layers::ChartLayer;
use quantick_orderflow::LaneSide;
use quantick_paper::PaperAccount;
use quantick_replay::recorder::{DealChip, DealRecordingAction, RecordingView};
use quantick_stores::config::AppConfig;
use quantick_workspace::canvas_layout::CanvasLayout;
use quantick_workspace::canvas_layout::clamp_pane_fraction;
use quantick_workspace::canvas_layout::{MAX_CONTEXT_PANES, PaneIdAllocator, PaneKind};
use quantick_workspace::market_settings_store::MarketSettingsStore;

impl<S: TabShell> Tab<S> {
    /// The canvas's leading pane — the top context chart, else the flow pane. A
    /// takeover fills the canvas with its plot colour and speaks in its palette.
    pub fn lead_pane(&self) -> &S::Pane {
        let time = self.canvas.layout.kinds().contains(&PaneKind::Time);
        let lead = self.time_panes.first().filter(|_| time);
        lead.unwrap_or(&self.flow_pane)
    }

    /// The pane at `viewer` while it shows other panes' marks: on screen,
    /// its own marks not hidden. Paint and pick both ask it, so a mark is
    /// never taken where it is not drawn.
    pub fn shared_viewer(&self, viewer: PaneIndex) -> Option<&S::Pane> {
        let shown = !self.canvas.pane_collapsed(PaneSide::from_index(viewer));
        let pane = self.pane_at(viewer).filter(|_| shown)?;
        (!pane.drawings.all_hidden()).then_some(pane)
    }

    /// The panes whose shared marks `viewer` shows: `quantick_drawings::mirror_owners`.
    pub fn mirror_owners(&self, viewer: PaneIndex) -> impl Iterator<Item = PaneIndex> + '_ {
        let key = move |pane| self.pane_at(pane)?.layout.drawings_key.as_ref();
        quantick_drawings::mirror_owners(self.pane_count(), viewer, key)
    }

    /// Bring the marks lent by layouts no pane of this tab holds up to
    /// `store` (`quantick_drawings::LentMarks`).
    pub fn follow_lent_marks(&mut self, store: &MarketSettingsStore) {
        let panes = std::iter::once(&self.flow_pane).chain(&self.time_panes);
        let keys = panes.filter_map(|pane| pane.layout.drawings_key.as_ref());
        self.core
            .lent_marks
            .follow(store, keys, &self.flow_pane.drawings);
    }

    /// The panes as one stack: the flow pane, then the context column.
    pub fn stack(&self) -> PaneStack<'_, S::Pane> {
        PaneStack {
            flow: &self.flow_pane,
            context: &self.time_panes,
        }
    }

    /// See [`Self::stack`].
    pub fn stack_mut(&mut self) -> PaneStackMut<'_, S::Pane> {
        self.stack_beside_core().1
    }

    /// Hand every context chart the grid the flow pane's tape captures at now,
    /// collapsed panes and hidden footprint layers included: one market, one
    /// price grid ([`PaneStackMut::follow_footprint_group`]).
    pub fn follow_market_footprint_group(&mut self) {
        if let Some(tape) = self.flow_pane.orderflow.as_mut() {
            let base = tape.capture_grouping_now();
            self.stack_mut().follow_footprint_group(base);
        }
    }

    /// The pane stack and the tab's core, borrowed apart.
    fn stack_beside_core(&mut self) -> (&mut TabCore<DrawingId>, PaneStackMut<'_, S::Pane>) {
        let (flow, context) = (&mut self.flow_pane, &mut self.time_panes);
        (&mut self.core, PaneStackMut { flow, context })
    }

    /// See [`PaneStackMut::move_context_pane`]; focus follows the moved pane,
    /// so the next command lands on the chart the trader was working with.
    /// Returns whether anything moved.
    pub fn move_context_pane(&mut self, tab_id: u64, from: PaneIndex, to: PaneIndex) -> bool {
        let Some((from_slot, to_slot)) = self.stack_mut().move_context_pane(from, to) else {
            return false;
        };
        (self.canvas).on_stack(|stack| stack.move_chart(from_slot, to_slot));
        self.focus = PaneSide::Time(to_slot);
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "LAYOUT_PANE_MOVED",
            tab_id = tab_id,
            from = from,
            to = to,
            "a context pane was moved within the stack"
        );
        true
    }

    /// See [`PaneStack::pane_count`].
    #[must_use]
    pub fn pane_count(&self) -> PaneIndex {
        self.stack().pane_count()
    }

    /// See [`PaneStack::pane_at`].
    #[must_use]
    pub fn pane_at(&self, index: PaneIndex) -> Option<&S::Pane> {
        self.stack().pane_at(index)
    }

    /// See [`PaneStackMut::pane_at_mut`].
    pub fn pane_at_mut(&mut self, index: PaneIndex) -> Option<&mut S::Pane> {
        self.stack_mut().pane_at_mut(index)
    }

    /// The first context pane, if this tab has built one.
    ///
    /// Most of the chrome speaks about *the* context chart because most
    /// layouts show one. The ones that show more reach for `time_panes`
    /// directly; this is the convenience, not the truth.
    #[must_use]
    pub fn time_pane(&self) -> Option<&S::Pane> {
        self.time_panes.first()
    }

    /// The first context pane, mutably.
    pub fn time_pane_mut(&mut self) -> Option<&mut S::Pane> {
        self.time_panes.first_mut()
    }

    /// Whether this tab has built any context pane at all.
    #[cfg(any(test, feature = "test-support"))]
    pub fn has_time_pane(&self) -> bool {
        !self.time_panes.is_empty()
    }

    /// The canvas width the last drawn frame used, for callers that have to
    /// reason in pixels without a frame in hand — the control plane's resize,
    /// which must honour the same floor a drag does.
    ///
    /// Zero before the first frame, which callers read as "no opinion" rather
    /// than as a canvas of no width.
    #[must_use]
    pub fn last_canvas_width(&self) -> f32 {
        self.canvas.last_canvas.w
    }

    /// Whether any context chart is actually on screen.
    ///
    /// Asked of what is drawn ([`Self::drawn_panes`]), never of a collapse
    /// flag: chrome re-deriving it one variant at a time got it wrong three
    /// times — the legend gate matched `TimeAndFlow` alone, a collapsed column
    /// drew one over the flow chart against a stale rect, and one chart folded
    /// in a grid hid every other chart's legend.
    #[must_use]
    pub fn shows_context_charts(&self) -> bool {
        matches!(self.drawn_panes().first(), Some(PaneSide::Time(_)))
    }

    /// See [`CanvasModel::focused_side`](crate::canvas_model::CanvasModel::focused_side).
    pub fn focused_side(&self) -> PaneSide {
        self.canvas.focused_side(self.time_panes.len(), self.focus)
    }

    /// See [`CanvasModel::drawn_panes`](crate::canvas_model::CanvasModel::drawn_panes).
    pub fn drawn_panes(&self) -> DrawnPanes {
        self.canvas.drawn_panes(self.time_panes.len())
    }

    /// See [`CanvasModel::context_panes_shown`](crate::canvas_model::CanvasModel::context_panes_shown).
    pub fn context_panes_shown(&self) -> usize {
        self.canvas.context_panes_shown(self.time_panes.len())
    }

    /// See [`PaneStack::pane`].
    pub fn pane(&self, side: PaneSide) -> &S::Pane {
        self.stack().pane(side)
    }

    /// See [`PaneStackMut::set_content_editing`].
    pub fn set_content_editing(&mut self, target: Option<(PaneSide, usize)>) {
        self.stack_mut().set_content_editing(target);
    }

    /// See [`PaneStackMut::pane_mut`].
    pub fn pane_mut(&mut self, side: PaneSide) -> &mut S::Pane {
        self.stack_mut().pane_mut(side)
    }

    /// See [`PaneStack::sides`].
    pub fn sides(&self) -> impl Iterator<Item = PaneSide> + '_ {
        self.stack().sides()
    }

    /// The pane every chrome surface reads from — see [`Self::focused_side`].
    pub fn focused_pane(&self) -> &S::Pane {
        self.pane(self.focused_side())
    }

    /// The chart the lock scripts' strip stands on: the one that sent the order,
    /// or the focused one once that is not drawn.
    pub fn strip_side(&self) -> PaneSide {
        let (sender, drawn) = (self.paper.lock_notices().chart(), self.drawn_panes());
        let sent = |side: &PaneSide| drawn.shows(*side) && Some(self.pane(*side).id) == sender;
        self.sides()
            .find(sent)
            .unwrap_or_else(|| self.focused_side())
    }

    /// See [`Self::focused_pane`].
    pub fn focused_pane_mut(&mut self) -> &mut S::Pane {
        self.pane_mut(self.focused_side())
    }

    /// See [`PaneStackMut::aim_drawing_at`]; focuses the side it names.
    pub fn aim_drawing_at(&mut self, pane: u64) -> bool {
        let Some(side) = self.stack_mut().aim_drawing_at(pane) else {
            return false;
        };
        self.focus = side;
        true
    }

    /// See [`PaneStack::drawing_side`].
    pub fn drawing_side(&self) -> PaneSide {
        self.stack().drawing_side(self.focused_side())
    }

    /// The pane every drawing surface reads from — see [`Self::drawing_side`].
    pub fn drawing_pane(&self) -> &S::Pane {
        self.pane(self.drawing_side())
    }

    /// See [`Self::drawing_pane`].
    pub fn drawing_pane_mut(&mut self) -> &mut S::Pane {
        self.pane_mut(self.drawing_side())
    }

    /// See [`PaneStack::panes`].
    pub fn panes(&self) -> impl Iterator<Item = (&S::Pane, PaneSide)> {
        self.stack().panes()
    }

    /// See [`PaneStackMut::panes_with_sides_mut`].
    pub fn panes_with_sides_mut(&mut self) -> impl Iterator<Item = (&mut S::Pane, PaneSide)> {
        self.stack_mut().panes_with_sides_mut()
    }

    /// See [`PaneStackMut::panes_mut`].
    pub fn panes_mut(&mut self) -> impl Iterator<Item = &mut S::Pane> {
        self.stack_mut().panes_mut()
    }

    /// The flow pane's tape.
    ///
    /// The flow pane is built with one ([`TabPane::flow`]) and never gives it
    /// up; the `Option` on the pane exists so a *time* pane can go without a
    /// book worker, not because this one can be missing.
    #[allow(
        clippy::expect_used,
        reason = "the flow pane is built with a tape and never drops it"
    )]
    pub fn tape(&self) -> &S::Flow {
        self.flow_pane
            .orderflow
            .as_ref()
            .expect("the flow pane is built with a tape and never drops it")
    }

    /// See [`Self::tape`].
    #[allow(
        clippy::expect_used,
        reason = "the flow pane is built with a tape and never drops it"
    )]
    pub fn tape_mut(&mut self) -> &mut S::Flow {
        self.flow_pane
            .orderflow
            .as_mut()
            .expect("the flow pane is built with a tape and never drops it")
    }

    /// Route the source clock through the applied chart tape before painting:
    /// the replay's playhead (`ReplayView::clock_after`),
    /// or the host's monotonic instant on a live feed.
    pub fn update_tape_clock_at(&mut self, monotonic_ms: u64) {
        let applied = self.flow_pane.series.state.trades();
        let applied_ms = applied.last().map(|trade| trade.timestamp_ms);
        match self
            .link
            .replay
            .as_ref()
            .map(|replay| replay.clock_after(applied.len()))
        {
            Some((position_ms, next_ms)) => {
                self.tape_mut()
                    .set_replay_clock_at(position_ms, applied_ms, next_ms);
            }
            None => self.tape_mut().set_live_clock_at(applied_ms, monotonic_ms),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl<S: TabShell> Tab<S> {
    /// The instances riding the pane on `side`, once it has held one.
    pub fn anchors_on(
        &self,
        side: PaneSide,
    ) -> Option<&quantick_strategy::anchors::StrategyAnchors<DrawingId>> {
        self.core.market.strategies.anchors(self.pane(side).id)
    }

    /// The strategies of the pane on `side`.
    pub fn strategies_on(
        &mut self,
        side: PaneSide,
    ) -> &mut crate::strategies::PaneStrategies<DrawingId> {
        let id = self.pane(side).id;
        self.core.market.strategies.pane_mut(id)
    }
}

/// The deal readings every pane retains: what the feed counts, what the REC
/// control asks for, and the views the chrome reads. What they decide is
/// [`TabDeals`]'s; the tab recuts the panes and reveals the folder.
impl<S: TabShell> Tab<S> {
    /// The recorder beside the pane stack, borrowed apart.
    pub fn deals(&mut self) -> TabDeals<'_, S::Pane> {
        let (core, stack) = self.stack_beside_core();
        TabDeals::new(&mut core.deal_recorder, stack)
    }

    /// A rewrite of the series is a rewrite: the view, the marks, the
    /// indicators and the strategies of a pane cutting by deals follow it the
    /// way they follow a spec switch, disarming as a replay seek does.
    fn recut_deals(&mut self, recut: DealRecut) {
        for index in recut {
            let reason = quantick_strategy::DisarmReason::TimelineReset;
            self.recut_pane_with(index, reason, |pane| pane.rebuild_bars());
        }
    }

    /// What a REC action left the tab.
    pub fn carry_out_deal(&mut self, outcome: DealOutcome) {
        match outcome {
            DealOutcome::Recut(recut) => self.recut_deals(recut),
            DealOutcome::Reveal(dir) => S::reveal(&dir),
            DealOutcome::Nothing => {}
        }
    }

    /// See [`TabDeals::observe`].
    pub fn observe_deal_counter(&mut self, sample: DealSample) {
        let now = self.core.now.wall_ms;
        let recut = self.deals().observe(sample, now);
        self.recut_deals(recut);
    }

    /// See [`TabDeals::tick`].
    pub fn tick_deal_recording(&mut self) {
        let (available, now) = (self.link.feed_capabilities.deal_counter, self.core.now);
        let recut = self.deals().tick(available, now.wall_ms);
        self.recut_deals(recut);
    }

    /// See [`TabDeals::retain`].
    pub fn retain_deal_samples(&mut self, samples: &[DealSample]) {
        let recut = self.deals().retain(samples);
        self.recut_deals(recut);
    }

    /// See [`TabDeals::execute`].
    pub fn apply_deal_recording(&mut self, act: DealRecordingAction) {
        let now = self.core.now.wall_ms;
        let outcome = self.deals().execute(act, now);
        self.carry_out_deal(outcome);
    }

    /// The recorder as the chrome sees it now ([`DealRecorder::live_view`]),
    /// judged on the tape's clock: the newest print the tab holds.
    ///
    /// [`DealRecorder::live_view`]: quantick_replay::recorder::DealRecorder::live_view
    #[must_use]
    pub fn deal_recording_view(&self) -> Option<RecordingView> {
        self.core
            .deal_recorder
            .live_view(self.link.replay.is_some(), self.link.latest_trade_ms)
    }

    /// See [`deals::chip`].
    #[must_use]
    pub fn deal_chip(&self) -> Option<DealChip> {
        let (replaying, latest) = (self.link.replay.is_some(), self.link.latest_trade_ms);
        deals::chip(&self.core.deal_recorder, &self.flow_pane, replaying, latest)
    }
}

/// The strategies armed on the panes, as the tab settles them against its
/// paper account, and the market state a rewound source throws away.
impl<S: TabShell> Tab<S> {
    /// Apply the cleanup the panes' drawing menus queued this frame — see
    /// [`PaneStack::strategy_cleanup`]. Runs on the UI frame that clicked,
    /// not on the next print: a cancel that waits for the market to move may
    /// lose the race to it.
    pub fn apply_strategy_cleanup(&mut self) {
        let stack = PaneStack {
            flow: &self.flow_pane,
            context: &self.time_panes,
        };
        for command in stack.strategy_cleanup(&mut self.core.market.strategies) {
            let _ = self
                .paper
                .account_mut()
                .borrow_mut()
                .apply_strategy_command(command);
        }
    }

    /// See [`PaneStackMut::pane_with_strategies`].
    #[cfg(any(feature = "harness", feature = "test-support", test))]
    pub fn pane_with_strategies(
        &mut self,
        side: PaneSide,
    ) -> (
        &mut S::Pane,
        &mut crate::strategies::PaneStrategies<DrawingId>,
    ) {
        let (core, stack) = self.stack_beside_core();
        stack.pane_with_strategies(side, &mut core.market.strategies)
    }

    /// Undo the last drawing edit on `side`, the pane the edit being undone
    /// acted on. Same orphan risk as the keyboard undo: the drawing an armed
    /// instance rides may just have been taken away, so its strategies are
    /// swept with it. A pane that has since gone is left alone: a stale
    /// context slot would otherwise resolve to the flow pane.
    pub fn undo_drawing(&mut self, side: PaneSide) {
        if self.sides().any(|s| s == side) {
            drop(self.apply_drawing_intent(side, DrawingIntent::Undo));
        }
    }

    /// Fold `intent` into `side`'s marks; whatever rode a mark that went is
    /// let go here, the other effects are the caller's.
    pub fn apply_drawing_intent(
        &mut self,
        side: PaneSide,
        intent: DrawingIntent,
    ) -> Vec<DrawingEffect> {
        let effects = quantick_drawings::update(&mut self.pane_mut(side).drawings, intent);
        if DrawingEffect::any_strand_riders(&effects) {
            self.sweep_strategy_orphans(side);
        }
        effects
    }

    /// Fold a keyboard `intent` into the active tab's drawing pane. Undo and
    /// Redo empty that pane's history first, then step the pane, on any tab,
    /// holding the newest step ([`Drawings::last_undo_seq`]); the active tab
    /// never changes.
    pub fn apply_drawing_intent_on(
        tabs: &mut Arrangement<Self>,
        intent: DrawingIntent,
    ) -> Vec<DrawingEffect> {
        let current = (tabs.active_id(), tabs[tabs.active_index()].drawing_side());
        let top: fn(&Drawings<DrawingTool>) -> Option<u64> = match intent {
            DrawingIntent::Undo => Drawings::last_undo_seq,
            DrawingIntent::Redo => Drawings::last_redo_seq,
            _ => |_| None,
        };
        let held = |tab: &Self, side| top(&tab.pane(side).drawings);
        let newest = tabs
            .iter_with_ids()
            .flat_map(|(id, tab)| {
                tab.sides()
                    .filter_map(move |s| Some((held(tab, s)?, (id, s))))
            })
            .max_by_key(|(seq, _)| *seq);
        let mine = held(&tabs[tabs.active_index()], current.1).is_some();
        let (id, side) = newest.filter(|_| !mine).map_or(current, |(_, at)| at);
        tabs.by_id_mut(id)
            .map(|tab| tab.apply_drawing_intent(side, intent))
            .unwrap_or_default()
    }

    /// See [`PaneStack::sweep_strategy_orphans`].
    pub fn sweep_strategy_orphans(&mut self, side: PaneSide) {
        let stack = PaneStack {
            flow: &self.flow_pane,
            context: &self.time_panes,
        };
        stack.sweep_strategy_orphans(side, &mut self.core.market.strategies);
    }

    /// Arm `form` on the drawing through its pane's strategies
    /// ([`PaneStackMut::arm_strategy`]), then settle what
    /// the arm owes the paper account and the alert sink.
    pub fn arm_strategy_instance(
        &mut self,
        alerts: &mut dyn quantick_alerts::delivery::AlertSink,
        side: PaneSide,
        drawing: DrawingId,
        form: &quantick_strategy::presets::StoredPreset,
        preset_label: String,
    ) -> Result<(), crate::error::SessionError> {
        let (core, stack) = self.stack_beside_core();
        let strategies = &mut core.market.strategies;
        let cue = stack.arm_strategy(side, strategies, drawing, form, preset_label)?;
        self.paper
            .account_mut()
            .borrow_mut()
            .set_bot_listening(true);
        // Only now, past every gate: the sink opens its device at arm time
        // so the first signal does not pay for it on the tape's path, but a
        // *refused* arm must open nothing. Ctrl+D over a band the copy
        // cannot be armed on discards the `Err` by design — the absent
        // badge is the message — and warming above the gates turned that
        // silence into an audio stack enumerated once per keypress, against
        // the sink's own promise that a chart which never arms an alarm
        // never touches a device.
        if let Some(cue) = cue {
            alerts.warm_up(cue);
        }
        Ok(())
    }

    /// Throw away everything loaded and wait for the source to refill it.
    ///
    /// Sent by a source that rewound — seeking a replay, for instance. The
    /// chart is rebuilt from the history that follows rather than patched,
    /// because bars that already closed cannot be reopened.
    pub fn reset_market_state(&mut self, keep_readings: bool) {
        self.core.session.timeline_reset();
        for pane in self.panes_mut() {
            pane.reset_series_with(keep_readings);
            // Indicators follow the chart into the empty state; the refill's
            // Backfilled event replays them (replay seek funnels through here,
            // so seeking inherits correct indicator behavior for free).
            pane.send_indicator_rebuild();
            pane.forget_lane_divider();
        }
        // Judgements armed on the old timeline do not carry into the rebuilt
        // one — the same honesty rule the simulator's flatten follows, with
        // the reason on the badge. No cleanup commands come back under this
        // reason: `paper.on_timeline_reset` below sweeps every order with the
        // honest `reset` label.
        let _ = (self.core.market.strategies)
            .disarm_all(quantick_strategy::DisarmReason::TimelineReset);
        self.drop_overlay_gestures();
        // The timeline these describe is the one being rebuilt. A gap
        // re-anchors itself by market time, so one left behind would paint
        // itself onto the refilled series as though a reconnect had happened.
        self.link.forget_timeline();
        self.core.history_trades = 0;
        // A run anchored to a tape that no longer exists cannot continue, and
        // `restart` below drops the waits its outstanding request would have
        // resolved. Its verdict goes with it.
        self.run_session(None, crate::Act::AbandonRun);
        self.link.latest_trade_latency_ms = None;
        self.link.latest_trade_ms = None;
        // The refill arrives as one backfill batch; keep the loading indicator
        // up until it lands. Requests sent to the source before the reset will
        // never be answered, so the count restarts rather than accumulates.
        self.run_session(None, crate::Act::OpeningFill(None));
        self.loading.restart(LoadingTask::History);
        let symbol = self.core.symbol.clone();
        self.tape_mut().reset_for_symbol(symbol);
        // The simulator flattens at its last mark and says so — a position
        // cannot honestly survive into a rebuilt timeline.
        self.paper.on_timeline_reset();
    }

    /// Switch which panes the canvas shows (§11).
    ///
    /// The first layout that needs the time pane builds it and seeds it from
    /// the trades the flow pane already holds, so it opens showing the same
    /// market rather than an empty chart waiting for the next print. Leaving
    /// a layout only stops drawing its pane: indicators, drawings and bars
    /// survive, and the pane keeps being fed, so re-showing it never has to
    /// catch up.
    ///
    /// Focus follows what the switch reveals: the pane that just appeared is
    /// the one the user asked to work on, so the chrome speaks for it without
    /// a second click. A switch that reveals nothing new (Time + Flow from
    /// Time + Flow) keeps the focus where it was.
    pub fn set_layout(&mut self, layout: CanvasLayout) {
        let built = self.time_panes.len();
        let Some(focus) = self.canvas.switch_layout(layout, built, self.focus) else {
            return;
        };
        // Seeding replays every retained trade, which on a deep history holds
        // the render thread long enough to notice. Armed here and done on the
        // next frame, exactly as a bar-spec change is: the frame carrying the
        // menu click paints the loading overlay first, so the wait reads as
        // the chart working rather than the app hanging.
        self.sync_bar_rebuild();
        self.focus = focus;
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "CANVAS_LAYOUT",
            layout = ?layout,
            time_pane_bars = self.time_pane().map(|pane| pane.series.state.bars().len()),
            action = if self.canvas.pending_context_panes > 0 {
                "build_time_pane_next_frame"
            } else {
                "relayout_canvas"
            },
            "canvas layout changed"
        );
    }

    /// The longest price the orders and their legs write in a price gutter, in
    /// characters. Counted on screen or off, so a scroll to one never moves the
    /// plot; the position's average is not, so averaging in never does.
    fn longest_order_price(&self) -> usize {
        let account: &PaperAccount = self.paper.account().borrow();
        let prices = account.prices();
        let mut levels: Vec<_> =
            (account.working_orders().iter().map(|order| order.price)).collect();
        let owners = account.bracket_owners();
        for (.., bracket, _) in owners.filter_map(|owner| account.bracket_owner(owner)) {
            for part in bracket.parts() {
                levels.extend([part.stop_loss, part.take_profit]);
            }
        }
        let texts = levels.into_iter().flatten().map(|price| prices.axis(price));
        texts.map(|text| text.len()).max().unwrap_or_default()
    }

    /// Tell every pane's price axes the symbol they show, the decimals the
    /// tab's quote is written in and the room its paper prices need, both
    /// sides of a split pane: one tab shows one symbol.
    fn sync_price_axes(&mut self, config: &AppConfig)
    where
        S::Flow: FlowLayers,
    {
        let feed = config.feed(&self.core.feed_id);
        let decimals = market_decimals(feed, &self.core.symbol, &self.link.quote);
        let symbol = self.core.symbol.clone();
        let account: &mut PaperAccount = self.paper.account_mut().borrow_mut();
        account.set_price_decimals(decimals);
        let paper = self.longest_order_price();
        for pane in self.panes_mut() {
            let shown = pane.layers.requested(ChartLayer::PaperTrading);
            for side in [LaneSide::Trail, LaneSide::Tape] {
                let view = pane.price_view_mut(side);
                view.set_market(&symbol);
                view.set_decimals(decimals);
                view.hold_tags(if shown { paper } else { 0 });
            }
        }
    }

    /// Settle what the tab's panes show before a frame paints them: build the
    /// context panes the last layout change asked for, if any are due, then
    /// give every price axis its symbol's decimals.
    ///
    /// Runs at the top of the frame after the click, so the overlay armed by
    /// [`Self::set_layout`] has already been painted once. `ids` is the
    /// window's allocator rather than the tab's: pane ids namespace the window's
    /// interaction state across the whole window, so a tab may not mint its
    /// own.
    pub fn apply_pending_layout(
        &mut self,
        tab_id: u64,
        config: &AppConfig,
        style: &ChartStyle,
        ids: &mut PaneIdAllocator,
    ) where
        S::Flow: FlowLayers,
    {
        // A chart a removal freed and a new slot sat on is built again, so it
        // never shows the removed chart's look; else the next free slot.
        let built = self.time_panes.len();
        let reseed = (self.canvas.seats.take_reseed()).filter(|seat| *seat < built);
        let slot = reseed.unwrap_or(built);
        let pane: Option<S::Pane> = match reseed {
            Some(seat) => Some(self.canvas.fresh_pane(seat, ids)),
            None => self.canvas.take_pending_pane(slot, ids),
        };
        let Some(mut pane) = pane else {
            self.sync_bar_rebuild();
            self.sync_price_axes(config);
            return;
        };
        pane.seed_from(
            self.flow_pane.series.state.trades(),
            self.flow_pane.series.state.backfill_trade_count(),
            self.flow_pane.series.state.deal_samples(),
        );
        // Seeded from what the flow pane shows, so it also takes every page
        // the flow pane holds unpublished — a run's held pages, a recut in
        // progress — and publishes the same tape its siblings will.
        for page in self.flow_pane.unpublished_history() {
            pane.receive_history(page, true);
        }
        pane.hold_history(self.core.session.history_reach_running());
        // The pane opens looking like the one it splits away from: a user who
        // switched the crosshair off is not asking for it back by opening a
        // second view of the same market. Orientation is part of that look —
        // an upside-down market does not turn back over by being given a
        // second view, and the boot's QUANTICK_INVERTED hook fires before
        // this pane exists at all.
        // Headless policy selects inheritable switches and marks their effects
        // as opening state, so feature owners do not create user undo entries.
        pane.inherit_layer_states(&self.flow_pane, style);
        for side in [LaneSide::Trail, LaneSide::Tape] {
            let inverted = self.flow_pane.price_view_of(side).is_inverted();
            pane.price_view_mut(side).set_inverted(inverted);
        }
        match reseed {
            Some(seat) => {
                // Whatever rode the chart this one replaces goes with it.
                self.core
                    .market
                    .strategies
                    .forget_pane(self.time_panes[seat].id);
                self.time_panes[seat] = pane;
            }
            None => self.time_panes.push(pane),
        }
        // One pane per frame, for the reason the first one waits a frame at
        // all: seeding replays every retained trade, and building three at
        // once would hold the render thread for three times as long. The
        // overlay stays up until the last one lands.
        self.sync_bar_rebuild();
        // Its copy counts against a running campaign's memory ceiling, and
        // there is something for a prefix to go in front of now.
        if reseed.is_none() {
            self.run_session(Some(config), crate::Act::PaneAdded { tab_id });
        }
        self.sync_price_axes(config);
    }

    /// The layout each pane opens on, from a saved workspace: the flow pane's
    /// now, each context pane's when it is built.
    ///
    /// `context` is the wire form — [`quantick_workspace::arrangement_document::LAYOUT_UNRECORDED`]
    /// for a slot the file did not state — and it is read back into an
    /// `Option` here, at the one place the file's shape meets the pane's.
    ///
    /// **Ordering.** This names what a pane *will* show; it does not move a
    /// pane that is already showing something. A caller that reaches a tab
    /// whose stack is standing must follow with
    /// `QuantickApp::reload_layouts`, which clears every pane's set and seeds
    /// it again from the layout named here — otherwise a seeded pane keeps
    /// the old layout's indicators, drawings and header label under the new
    /// layout's id, and the next edit is written into the wrong entries.
    /// Both callers do (`restore_workspace` and the bundle import, each
    /// through `reload_cockpit_stores`).
    pub fn set_opening_layouts(&mut self, flow: Option<u64>, context: &[u64]) {
        self.flow_pane
            .request_opening_layout(flow.map(quantick_workspace::layout_document::LayoutId));
        self.canvas.context_opening.layouts = context
            .iter()
            .map(|id| {
                (*id != quantick_workspace::arrangement_document::LAYOUT_UNRECORDED).then_some(*id)
            })
            .take(MAX_CONTEXT_PANES)
            .collect();
        // A context pane already built takes its name now: an import lands on
        // a tab whose stack is standing, and the stash alone would only reach
        // the panes still to come.
        for (slot, pane) in self.time_panes.iter_mut().enumerate() {
            if let Some(id) = context
                .get(slot)
                .copied()
                .filter(|id| *id != quantick_workspace::arrangement_document::LAYOUT_UNRECORDED)
            {
                pane.request_opening_layout(Some(quantick_workspace::layout_document::LayoutId(
                    id,
                )));
            }
        }
    }

    pub fn candle_styles(&self) -> Vec<quantick_workspace::arrangement_document::SavedPaneStyle> {
        quantick_stores::pane_style::capture_all(
            self.panes()
                .enumerate()
                .map(|(index, (pane, _))| (index, pane.presentation.candles)),
            &self.canvas.context_opening.styles,
        )
    }

    pub fn restore_candle_styles(
        &mut self,
        saved: &[quantick_workspace::arrangement_document::SavedPaneStyle],
    ) {
        self.flow_pane.presentation.candles = quantick_stores::pane_style::restore(saved, 0);
        for (index, pane) in self.time_panes.iter_mut().enumerate() {
            pane.presentation.candles = quantick_stores::pane_style::restore(saved, index + 1);
        }
        let existing = self.time_panes.len();
        self.canvas.context_opening.set_styles(saved, existing);
    }

    /// Put this tab's canvas back the way a saved workspace recorded it: the
    /// layout, the divider, the focused pane, and the bar rule each context
    /// pane opens on.
    ///
    /// One method rather than four public fields, because the order matters
    /// and only the tab knows it. The opening rules have to be set *before*
    /// [`Self::set_layout`] arms the time pane, or the pane is built on the
    /// header default and the saved rule lands one frame too late. The
    /// focus is applied *after*, because `set_layout` moves it to whatever the
    /// switch reveals — right for a menu click, wrong for a restore, where the
    /// saved focus is the answer.
    ///
    /// Startup-scoped, like [`Self::apply_feed_declared_layout`]: the only
    /// caller is the app restoring a workspace into a tab it has just opened.
    pub fn restore_canvas(
        &mut self,
        layout: CanvasLayout,
        split_fraction: Option<f32>,
        collapse: CanvasCollapseRestore<'_>,
        focus: Option<PaneSide>,
        context_bars: &[quantick_chart::state::BarConfiguration],
        legends: LegendFold,
    ) {
        self.canvas.open_context_on(context_bars);
        self.set_layout(layout);
        // *After* `set_layout`, for the reason the focus below is: a switch
        // opens the column it just revealed, which is right for a menu click
        // and wrong for a restore, where the saved state is the answer.
        // Assigned before, a workspace saved with its charts put away reopened
        // with them out — and the next `capture_arrangement` wrote that over
        // the trader's choice.
        self.canvas.fold(false, collapse.context);
        self.canvas.fold(true, collapse.flow && !collapse.context);
        self.canvas
            .restore_context_heights(collapse.heights, collapse.collapsed_slots);
        if let Some(fraction) = split_fraction {
            self.canvas.split_fraction = clamp_pane_fraction(fraction);
        }
        if let Some(side) = focus {
            self.focus = side;
        }
        self.flow_pane.legend_collapsed = legends.flow;
        // The time pane may not exist yet. `set_layout` only *arms* it
        // (`pending_time_pane`); `apply_pending_layout` builds it a frame
        // later, which is the very reason the opening interval above is
        // stashed rather than assigned. Writing the fold here alone would
        // write it to `None` and the pane would open expanded — and the next
        // `capture_arrangement` would then persist that `false` over the
        // trader's choice.
        self.canvas.time_pane_opening_legend_collapsed = legends.time;
        if let Some(time) = self.time_pane_mut() {
            time.legend_collapsed = legends.time;
        }
    }

    /// Let every pane's selectors settle, then mirror the result onto the
    /// rebuild indicator (`sync_bar_rebuild`).
    pub fn apply_spec_changes(&mut self) {
        // Every pane, by address. Settling "the flow pane and the time pane"
        // left the second stacked chart's selector armed for ever: its header
        // chip lit, its interval changed, and its bars never rebuilt.
        for pane in 0..self.pane_count() {
            self.apply_spec_change_at(pane);
        }
        self.sync_bar_rebuild();
    }

    /// The rebuild indicator is state, not a begin/end count: up while a
    /// context pane is still due or any pane's spec change is pending. A
    /// count leaked on a background tab, which never runs
    /// [`Self::apply_spec_changes`] to correct it.
    fn sync_bar_rebuild(&mut self) {
        let rebuilding = self.canvas.pending_context_panes > 0
            || self
                .panes()
                .any(|(pane, _)| pane.spec.pending().is_some() || pane.recut_pending().is_some());
        self.loading.set_active(LoadingTask::BarRebuild, rebuilding);
    }

    /// Apply one pane's bar-type/parameter change once its selector settles
    /// ([`PaneStackMut::settle_spec`]).
    ///
    /// The panes run this independently: each pane's own header governs that
    /// pane (§11), so a change to one must not rebuild the chart beside it.
    fn apply_spec_change_at(&mut self, index: PaneIndex) {
        // A selector back on the bars shown takes the switch back.
        if let Some(pane) = self.pane_at_mut(index)
            && pane.series.state.spec() == &pane.spec.spec()
        {
            pane.cancel_recut();
        }
        if let Some(desired) = self.stack_mut().settle_spec(index) {
            self.recut_on_spec(index, desired);
        }
    }

    /// Show the bars that were cut beside the frame and are complete. Every
    /// drain asks, so a tab behind another gets its own too. While the
    /// trader's hand holds the chart, a drawing or an order on any pane, all
    /// wait: nothing moves under it.
    pub(super) fn land_recuts(&mut self) {
        // A pane drawn says so again each frame; one no longer drawn cannot.
        let held = (self.panes_mut()).fold(false, |held, pane| {
            std::mem::take(&mut pane.hand.held) | held
        });
        if held || self.panes().all(|(pane, _)| pane.recut_pending().is_none()) {
            // A feed reset drops a cut with no frame to take the mark down.
            self.sync_bar_rebuild();
            return;
        }
        for index in 0..self.pane_count() {
            let Some(pane) = self.pane_at_mut(index) else {
                continue;
            };
            if pane.recut_failed() {
                let spec = pane.spec.spec();
                pane.cancel_recut();
                self.recut_on_new_rule(index, |pane| pane.set_spec(spec));
            } else if let Some(cut) = pane.take_recut() {
                self.recut_on_new_rule(index, |pane| pane.install_recut(cut));
            }
        }
        self.sync_bar_rebuild();
    }

    /// Re-cut the pane at `index` on `spec`, as every spec change does. A long
    /// tape is cut beside the frame: the strategies disarm now, and the chart
    /// changes when [`Self::land_recuts`] finds the new bars.
    fn recut_on_spec(&mut self, index: PaneIndex, spec: quantick_chart::state::BarConfiguration) {
        let reason = quantick_strategy::DisarmReason::BarSpecChanged;
        let Some(pane) = self.pane_at_mut(index) else {
            return;
        };
        if pane.recut_pending() == Some(spec) {
            return;
        }
        let state = &pane.series.state;
        if state.spec() == &spec || state.trades().len() <= HISTORY_WORKER_TRADES {
            pane.cancel_recut();
            self.recut_on_new_rule(index, |pane| pane.set_spec(spec));
            return;
        }
        pane.recut_beside(spec);
        self.disarm_pane(index, reason);
    }

    /// Recut the pane at `index` for a new bar rule, and fit the price to its
    /// bars as they show: the old scale may not hold them.
    fn recut_on_new_rule(
        &mut self,
        index: PaneIndex,
        recut: impl FnOnce(&mut PaneCore<S::Threads, S::Flow>),
    ) {
        let reason = quantick_strategy::DisarmReason::BarSpecChanged;
        self.recut_pane_with(index, reason, |pane| {
            recut(pane);
            pane.price_view_mut(quantick_orderflow::LaneSide::Trail)
                .fit_new_rule();
        });
    }

    /// Disarm the strategies of the pane at `index`, saying why. The tape
    /// itself continues, so any pending bot entry is swept here and now,
    /// through the same funnel manual orders use.
    fn disarm_pane(&mut self, index: PaneIndex, reason: quantick_strategy::DisarmReason) {
        let Some(pane) = self.pane_at_mut(index) else {
            return;
        };
        let id = pane.id;
        let cleanup = self.core.market.strategies.pane_mut(id).disarm_all(reason);
        for command in cleanup {
            let _ = self
                .paper
                .account_mut()
                .borrow_mut()
                .apply_strategy_command(command);
        }
    }

    /// Apply one complete rule through the shared selector-and-recut path
    /// ([`PaneStackMut::select_bar_spec`]). The toolbar and control plane land here.
    pub fn set_pane_bar_spec(
        &mut self,
        index: usize,
        spec: impl Into<quantick_chart::state::BarConfiguration>,
    ) -> Result<bool, SelectionError> {
        let capabilities = self.link.feed_capabilities;
        let selected = self
            .stack_mut()
            .select_bar_spec(index, spec.into(), capabilities)?;
        let Some(spec) = selected else {
            return Ok(false);
        };
        self.recut_on_spec(index, spec);
        self.sync_bar_rebuild();
        Ok(true)
    }

    /// Re-cut one pane while preserving its view and drawing anchors and
    /// disarming strategies that belonged to the old timeline.
    pub fn recut_pane_with(
        &mut self,
        index: PaneIndex,
        reason: quantick_strategy::DisarmReason,
        recut: impl FnOnce(&mut PaneCore<S::Threads, S::Flow>),
    ) {
        let Some(pane) = self.pane_at_mut(index) else {
            return;
        };
        let mark = pane.begin_recut(recut);
        // The venue prefix folds to the new interval before the view is
        // reanchored: the market time the user was looking at has to
        // resolve against the series they will be looking at. Either pane:
        // `bars → time` on the flow pane is exactly the spec change this
        // refold exists for (audit S1).
        //
        // Installing a prefix rebuilds the indicators over the whole
        // composed series, so the plain rebuild is only sent when the
        // refold did not — two rebuilds of ~130k bars per settled drag
        // frame, with no coalescing in the worker, is the cost of sending
        // both.
        let refolded = self.refold_history_prefix().rebuilt_panes & (1 << index) != 0;
        let Some(pane) = self.pane_at_mut(index) else {
            return;
        };
        if !refolded {
            pane.send_indicator_rebuild();
        }
        pane.finish_recut(mark);
        // The strategies do not follow: the body average that defines a
        // force bar means something else under another bar spec.
        self.disarm_pane(index, reason);
        self.drop_overlay_gestures();
    }
}
