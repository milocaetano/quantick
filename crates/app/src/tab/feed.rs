//! The feed's life: switching it, draining it, and losing and regaining it.
//!
//! A tab's connection to a market from the moment it is chosen to the moment
//! it is replaced. Choosing and re-choosing a source (with the depth capture
//! and the presets that follow a switch), the per-frame drains that move
//! trades and depth events into the panes, and the recovery paths — replay
//! opened and closed, a reconnect, a reload, a gap marked where market time
//! has no print. Written against the `FeedEvent` channel alone, so a replay
//! and a live venue take the same path through it.

use std::time::Instant;

use eframe::egui;
use quantick_chart_interaction::live_trade_plan::{LiveTradePlan, LiveTradeStage};
use quantick_chart_interaction::tab_drain_plan::{TabDrainPlan, TabDrainStage};
use tokio::sync::mpsc;

use super::panes::pane_views;
use super::{BOOK_DRAIN_BUDGET, BOOK_GENERATION_STRIDE, CanvasLayout, HistoryPolicy, Tab};
use crate::config::{AppConfig, FeedCapabilities};
use crate::loading::LoadingTask;
use crate::metrics;
use crate::pane::PaneSide;
use crate::strategy_anchors::TabCore;
use quantick_engine::Trade;
use quantick_feed as feed;
use quantick_feed::history_reach::HistoryReach;
use quantick_feed::history_run::{Cancelled, Press};
use quantick_feed::stall::Stall;
use quantick_feed::{FeedCommand, FeedEvent};
use quantick_layers::ChartLayer;
use quantick_session::live_sync::LiveSync;
use quantick_session::live_trade::{self, PaneFold};
use quantick_session::strategies::LiveClose;
use quantick_session::tab_core::drain::{self, DepthPull, DrainOwners, DrainParts, DrainReset};
use quantick_session::tab_core::source::SourceCommand;
use quantick_session::{
    Act, Delivery, Effect, FeedRequest, Msg, OlderCandles, Refusal, TabView, Wait, WaitChange,
};
use quantick_stores::bubble_asset_store::{AssetBinding, SharedAssetBubbles};
use quantick_strategy::sound::Cue;

/// The actual effect owners for one print; no app, transport or layout access.
struct LiveTradeOwners<'a> {
    paper: &'a mut crate::paper_trading::PaperTrading,
    flow: &'a mut crate::pane::ChartPane,
    context: &'a mut [crate::pane::ChartPane],
    observer: &'a mut dyn super::alerts::Observer,
    received_at_ms: i64,
    /// Tags each pane's closes with this print's market and that pane's bars.
    alarms: quantick_stores::script_alarms::Tagger<'a>,
}

/// The effect sink for [`quantick_session::market::TabMarket::execute_live_trade`].
impl live_trade::LiveTradeOwners for LiveTradeOwners<'_> {
    type Drawing = crate::drawings::DrawingId;
    fn paper_trade(&mut self, trade: &Trade) {
        self.paper.on_trade(trade);
    }
    fn pane_count(&self) -> usize {
        1 + self.context.len()
    }
    fn fold_pane(&mut self, pane: usize, trade: &Trade) -> PaneFold {
        let pane = match pane.checked_sub(1) {
            None => &mut *self.flow,
            Some(at) => &mut self.context[at],
        };
        let mut fold = PaneFold::new(pane.id);
        let tag = self.alarms.tag(*pane.series.state.spec());
        pane.ingest_live_trade_observed(trade, tag, &mut |_, closed, slot| {
            fold.close(&closed.bar, closed.poc, slot);
        });
        fold
    }
    fn observe_alert(&mut self, pane: usize, trade: &Trade, close: Option<&LiveClose>) {
        let pane = pane
            .checked_sub(1)
            .map_or(&*self.flow, |at| &self.context[at]);
        let close = close.map(|close| (&close.bar, close.slot));
        let received_at_ms = self.received_at_ms;
        let observation = super::alerts::Observation {
            trade,
            received_at_ms,
            close,
        };
        self.observer
            .pane(super::alerts::facts(pane), Some(observation));
    }
    fn evaluate_strategies(
        &mut self,
        strategies: &mut crate::strategy_anchors::TabStrategies,
        now_ms: u64,
    ) -> Vec<Cue> {
        let panes = std::iter::once(&self.flow.core).chain(self.context.iter().map(|p| &p.core));
        quantick_ui_model::pane_strategies::evaluate(self.paper, strategies, panes, now_ms)
    }
}

/// The tab as the feed drain's owners, with the alert observer the frame lends.
struct TabDrain<'a> {
    tab: &'a mut Tab,
    observer: &'a mut dyn super::alerts::Observer,
}

/// The effect sink for [`drain::drain_source`] and [`drain::drain_book`].
impl DrainOwners for TabDrain<'_> {
    type Pane = crate::pane::ChartPane;
    type Drawing = crate::drawings::DrawingId;
    type Depth = quantick_feed::DepthEvent;
    fn parts(&mut self) -> DrainParts<'_, Self::Pane, Self::Drawing> {
        let Tab {
            core,
            link,
            flow_pane,
            time_panes,
            ..
        } = &mut *self.tab;
        let replay = link.replay.as_ref();
        DrainParts {
            core,
            seams: &mut link.seams,
            integrity: &mut link.feed_integrity,
            quote: &mut link.quote,
            latest_trade_ms: &mut link.latest_trade_ms,
            replay: replay.map(|replay| replay.session.path.as_path()),
            stack: quantick_session::pane_stack::PaneStackMut {
                flow: flow_pane,
                context: time_panes,
            },
        }
    }
    fn next_event(&mut self) -> Option<FeedEvent> {
        self.tab.link.next_event(&self.tab.core.symbol)
    }
    fn hydration_reset(&mut self, reset: DrainReset) {
        self.observer.reset(match reset {
            DrainReset::Hydration => quantick_alerts::ResetReason::Hydration,
            DrainReset::ReplaySeek => quantick_alerts::ResetReason::ReplaySeek,
        });
    }
    fn end_history_loading(&mut self) {
        self.tab.loading.end(LoadingTask::History);
    }
    fn act(&mut self, act: Act<'_>) {
        self.tab.run_session(None, act);
    }
    fn live_trade(&mut self, trade: &Trade, received_at_ms: i64) {
        (self.tab).ingest_live_trade_observed(trade, received_at_ms, self.observer);
    }
    fn paper_set_symbol(&mut self) {
        self.tab.paper.set_symbol(&self.tab.core.symbol);
    }
    fn paper_seed(&mut self, trade: &Trade) {
        self.tab.paper.seed(trade);
    }
    fn observe_deal_counter(&mut self, sample: quantick_engine::DealSample) {
        self.tab.observe_deal_counter(sample);
    }
    fn tick_deal_recording(&mut self) {
        self.tab.tick_deal_recording();
    }
    fn reset_market_state(&mut self) {
        self.tab.reset_market_state(true);
    }
    fn poll_history_publication(&mut self) {
        self.tab.poll_history_publication();
    }
    fn next_depth(&mut self) -> DepthPull<Self::Depth> {
        match self.tab.link.book_events.try_recv() {
            Ok(event) => DepthPull::Event(event),
            Err(mpsc::error::TryRecvError::Empty) => DepthPull::Empty,
            Err(mpsc::error::TryRecvError::Disconnected) => DepthPull::Closed,
        }
    }
    fn apply_depth(&mut self, event: Self::Depth, received_at_ms: i64) {
        self.tab.link.observe_book_arrival(received_at_ms);
        (self.tab.tape_mut()).handle_depth_event_at(event, received_at_ms);
    }
    fn capturing_depth(&self) -> bool {
        self.tab.tape().enabled()
    }
    fn depth_closed_reported(&mut self) -> &mut bool {
        &mut self.tab.link.book.channel_closed_reported
    }
}

#[cfg(test)]
impl Tab {
    /// A drain whose stages run in the given order, for the mutant-order
    /// proofs; production drains only through the validated plan.
    pub(crate) fn drain_feed_test_order(
        &mut self,
        tab_id: u64,
        wall_clock_ms: impl FnMut() -> i64,
        stages: impl IntoIterator<
            Item = quantick_chart_interaction::source_drain_plan::SourceDrainStage,
        >,
    ) {
        self.drain_feed_with_stages(tab_id, wall_clock_ms, stages, &mut ());
    }
    /// A tab intake whose stages run in the given order, for the
    /// mutant-order proofs; production drains only through the validated plan.
    pub(crate) fn drain_frame_test_order(
        &mut self,
        tab_id: u64,
        config: &AppConfig,
        policy: HistoryPolicy,
        stages: impl IntoIterator<Item = TabDrainStage>,
    ) {
        self.drain_frame_with_stages(tab_id, config, policy, stages, &mut ());
    }
    /// *Load older candles* judged on `capabilities`, as the toolbar
    /// presses it; reports whether the request went out.
    pub fn request_older_ohlcv_history(
        &mut self,
        tab_id: u64,
        capabilities: FeedCapabilities,
    ) -> bool {
        let judged = Judged {
            config: None,
            capabilities,
            now: Instant::now(),
        };
        let mut run = SessionRun::default();
        self.carry_out_session(judged, Act::LoadOlderCandles { tab_id }, &mut run);
        run.sent
    }
    /// Shorthand for a test that only needs the yes/no.
    pub fn can_load_older_candles(&self, capabilities: FeedCapabilities) -> bool {
        self.older_candles(capabilities).is_available()
    }
    pub(crate) fn ingest_live_trade_test_order(
        &mut self,
        trade: &Trade,
        stages: impl IntoIterator<Item = LiveTradeStage>,
        clock: impl FnMut() -> i64,
    ) {
        self.ingest_live_trade_with_stages(trade, trade.timestamp_ms, stages, clock, &mut ());
    }
}

impl Tab {
    /// Allocate a capture generation well above all reconnect generations from
    /// the previous UI capture epoch.
    pub fn next_book_generation(&mut self) -> u64 {
        let book = &mut self.link.book;
        book.capture_epoch = book.capture_epoch.saturating_add(1);
        book.capture_epoch.saturating_mul(BOOK_GENERATION_STRIDE)
    }

    /// Keep the recorder running for any feed that can stream depth.
    ///
    /// Capture is a data concern: it starts with the feed and stops only when
    /// the market itself changes (feed/symbol switch, or a replay taking the
    /// chart over). Showing and hiding the map never reaches this far, which is
    /// what lets a hidden heatmap come back with its history intact.
    ///
    /// Recording with nobody watching stays inside the retention budget the
    /// heatmap already had — `retention_ms` (30 min by default) bounded by
    /// `max_history_runs` / `max_history_bytes` — so the ceiling is the same
    /// one an open map pays for, not a new one.
    ///
    /// Idempotent and cheap, so the frame loop can call it as a heartbeat on
    /// top of the lifecycle calls: already recording costs one bool read, and
    /// a replay costs one more `Option` check.
    pub fn ensure_book_capture(&mut self, config: &AppConfig) {
        if self.tape().enabled() || !self.capabilities(config).book_capture {
            return;
        }
        self.request_book_capture(config, true);
    }

    /// Start or stop the independent depth pipeline without touching aggTrades
    /// or candle construction. UI state changes only if the command is queued.
    pub fn request_book_capture(&mut self, config: &AppConfig, enabled: bool) {
        if !self.capabilities(config).book_capture {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HEATMAP_PROVIDER_UNSUPPORTED",
                feed = self.core.feed_id.as_str(),
                symbol = self.core.symbol.as_str(),
                enabled,
                action = "leave_capture_disabled",
                "selected provider has no order-book pipeline"
            );
            return;
        }

        let generation = self.next_book_generation();
        let command = FeedCommand::SetBookCapture {
            enabled,
            initial_generation: generation,
        };
        match self.link.commands.try_send(command) {
            Ok(()) => self.tape_mut().set_enabled(enabled, generation),
            Err(mpsc::error::TrySendError::Full(_)) => tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HEATMAP_COMMAND_BACKPRESSURE",
                symbol = self.core.symbol.as_str(),
                enabled,
                generation,
                action = "retry_on_next_frame",
                "book capture command channel is full"
            ),
            Err(mpsc::error::TrySendError::Closed(_)) => tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HEATMAP_COMMAND_CHANNEL_CLOSED",
                symbol = self.core.symbol.as_str(),
                enabled,
                generation,
                action = "keep_current_capture_state",
                "book capture command channel is closed"
            ),
        }
    }

    /// Restart capture after a semantic configuration change such as base
    /// price grouping. The view commits its staged reset only after this
    /// command is accepted, preserving current history on backpressure.
    pub fn restart_book_capture(&mut self) {
        if !self.tape().enabled() {
            return;
        }
        let generation = self.next_book_generation();
        match self
            .link
            .commands
            .try_send(FeedCommand::RestartBookCapture {
                initial_generation: generation,
            }) {
            Ok(()) => self.tape_mut().accept_capture_grouping_restart(generation),
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.tape_mut()
                    .reject_capture_grouping_restart("command_channel_full");
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "HEATMAP_RESTART_BACKPRESSURE",
                    symbol = self.core.symbol.as_str(),
                    generation,
                    action = "keep_existing_capture",
                    "book restart command channel is full"
                );
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                self.tape_mut()
                    .reject_capture_grouping_restart("command_channel_closed");
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "HEATMAP_RESTART_CHANNEL_CLOSED",
                    symbol = self.core.symbol.as_str(),
                    generation,
                    action = "keep_existing_capture",
                    "book restart command channel is closed"
                );
            }
        }
    }

    /// Stream the selection when it differs from what runs
    /// ([`SourceCommand::Switch`]). Reports a changed selection even when a
    /// missing provider restores it, so the layout follows the settled tab.
    pub fn maybe_switch_feed(&mut self, config: &AppConfig) -> bool {
        let switch = SourceCommand::Switch;
        (super::source_owners::execute(self, config, switch, &mut feed::spawn_live))
            .selection_changed()
    }

    /// Bring the arrived-at asset's own bubble settings on screen, filing the
    /// leaving asset's edits first. A hop inside one asset (`WIN$N` to
    /// `WINV26`) keeps what is on screen, edits included.
    pub fn apply_asset_bubbles_after_switch(&mut self, config: &AppConfig) {
        let Some(binding) = self.tape().asset() else {
            return;
        };
        if binding.key()
            == config
                .bubble_asset(&self.core.feed_id, &self.core.symbol)
                .key
        {
            return;
        }
        let store = binding.store().clone();
        self.sync_asset_bubbles();
        self.bind_asset_bubbles(config, &store);
    }

    /// Put this tab's asset's bubble settings from `store` on screen
    /// ([`AssetBinding::bind`]).
    pub fn bind_asset_bubbles(&mut self, config: &AppConfig, store: &SharedAssetBubbles) {
        let (candle, presets) = (
            ChartLayer::CandleAggression.0.default_on,
            self.tape().bubble_presets(),
        );
        let market = (self.core.feed_id.as_str(), self.core.symbol.as_str());
        let (binding, settings) =
            AssetBinding::bind(store.clone(), config, market, presets, candle);
        self.set_candle_aggression(settings.candle_aggression);
        self.tape_mut().bind_asset(binding, &settings);
    }

    /// The frame loop's step: wear what another tab filed for this asset,
    /// else file what this tab changed — never a stale whole look over it.
    pub fn sync_asset_bubbles(&mut self) {
        let candle = self
            .flow_pane
            .layers
            .requested(ChartLayer::CandleAggression);
        if let Some(adopted) = self.tape_mut().sync_asset(candle) {
            self.set_candle_aggression(adopted);
        }
    }

    fn set_candle_aggression(&mut self, on: bool) {
        let state = std::collections::BTreeMap::from([(ChartLayer::CandleAggression, on)]);
        quantick_layers::apply_states(&mut self.flow_pane.layer_write(), &state);
    }

    /// Open wearing the layout the feed declares, if it declares one.
    ///
    /// Startup-scoped, like `default_feed`: it decides what a tab on this
    /// feed *opens* showing, and never touches a layout the user has since
    /// chosen — the callers are tab creation, nothing else. A feed with no
    /// `default_layout` changes nothing, so the factory default stays the
    /// flow pane (the decision on record in the UX audit §3).
    pub fn apply_feed_declared_layout(&mut self, config: &AppConfig) {
        let Some(declared) = config
            .feed(&self.core.feed_id)
            .and_then(|feed| feed.default_layout)
        else {
            return;
        };
        let layout = CanvasLayout::from(declared);
        // A declared time-bar spec names the interval the declared layout's
        // time pane opens on; the pane's own header takes over from there.
        if layout.shows_time()
            && let Some(ms) = config
                .startup_spec_for(&self.core.feed_id)
                .and_then(|spec| spec.time_interval_ms())
        {
            self.canvas.time_pane_opening_interval_ms = ms;
        }
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "FEED_DECLARED_LAYOUT",
            feed = %self.core.feed_id,
            layout = ?layout,
            action = "open_declared_layout",
            "feed declares an opening layout; applied"
        );
        self.set_layout(layout);
        // Opening is not switching. [`Self::set_layout`] focuses whatever the
        // switch revealed, which is right for a menu click — the trader asked
        // for that pane. On a tab that has never been on screen there was no
        // gesture and nothing was revealed, and leaving the focus there put a
        // fresh window's status line and commands on the *context* chart:
        // the first thing a trader touched changed the timeframe pane instead
        // of the flow chart quantick exists to show. So the flow pane takes
        // the focus whenever this layout draws it.
        self.focus = if layout.shows_flow() {
            PaneSide::Flow
        } else {
            PaneSide::Time(0)
        };
    }

    /// One frame of this tab's intake, in the registered order of
    /// [`TabDrainPlan`].
    ///
    /// Production drains only through the validated plan; tests replay a
    /// swapped order through these same stage bodies, via the `#[cfg(test)]`
    /// door, to show what the declaration prevents.
    #[cfg(test)]
    pub fn drain_frame(&mut self, tab_id: u64, config: &AppConfig, policy: HistoryPolicy) {
        self.drain_frame_observed(tab_id, config, policy, &mut ());
    }

    pub(crate) fn drain_frame_observed(
        &mut self,
        tab_id: u64,
        config: &AppConfig,
        policy: HistoryPolicy,
        observer: &mut dyn super::alerts::Observer,
    ) {
        super::alerts::observe_alert_lifecycle(self, observer);
        self.drain_frame_with_stages(tab_id, config, policy, TabDrainPlan::stages(), observer);
        super::alerts::observe_alert_lifecycle(self, observer);
        let offline = self.core.connection.is_offline();
        let (limits, now) = (
            config.sync_limits(&self.core.feed_id),
            metrics::wall_clock_ms(),
        );
        let gate = self.link.sync_at(&self.core.symbol, offline, limits, now);
        self.paper.follow_feed(LiveSync::Gate(gate));
    }

    fn drain_frame_with_stages(
        &mut self,
        tab_id: u64,
        config: &AppConfig,
        policy: HistoryPolicy,
        stages: impl IntoIterator<Item = TabDrainStage>,
        observer: &mut dyn super::alerts::Observer,
    ) {
        for stage in stages {
            match stage {
                TabDrainStage::ReceiveSource => {
                    self.drain_feed_with_stages(
                        tab_id,
                        metrics::wall_clock_ms,
                        quantick_chart_interaction::source_drain_plan::SourceDrainPlan::stages(),
                        observer,
                    );
                    let feed = config.feed(&self.core.feed_id);
                    let tick = feed.and_then(|f| f.widget_tick(&self.core.symbol));
                    let costs = config.fill_costs(&self.core.feed_id, &self.core.symbol);
                    self.paper.follow_feed(LiveSync::Declared { tick, costs });
                }
                TabDrainStage::ApplyIndicatorResults => {
                    for pane in self.panes_mut() {
                        pane.apply_indicator_events();
                    }
                }
                TabDrainStage::ReceiveBook => self.drain_book_feed(),
                TabDrainStage::ReceiveNotices => self.drain_notices(),
                // "Always recording" true by construction: a start command
                // lost to a momentarily full channel heals on the next frame
                // instead of leaving the session silently unrecorded. Free
                // while it is running: one bool read and an early return.
                TabDrainStage::BookCaptureHeartbeat => self.ensure_book_capture(config),
                // The window's switches; a press queued behind the opening
                // fill begins, and a run paused while hidden resumes, once
                // the tab can serve it.
                TabDrainStage::MirrorHistoryPolicy => {
                    self.run_session(Some(config), Act::MirrorPolicy(policy));
                }
                // MetaTrader narrows its capabilities when the bridge says
                // hello, after the pane may already have asked and been told
                // there was nothing held. Watching the edge asks again once
                // the answer can be a real one.
                TabDrainStage::PollCandleHistory => {
                    self.run_session(Some(config), Act::PollCandles { tab_id });
                }
            }
        }
    }

    #[cfg(test)]
    pub fn drain_feed(&mut self, tab_id: u64) {
        self.drain_feed_with_clock(tab_id, metrics::wall_clock_ms);
    }

    /// Clock-injected drain used to prove that one UI cycle is one observation.
    #[cfg(test)]
    pub fn drain_feed_with_clock(&mut self, tab_id: u64, wall_clock_ms: impl FnMut() -> i64) {
        self.drain_feed_with_stages(
            tab_id,
            wall_clock_ms,
            quantick_chart_interaction::source_drain_plan::SourceDrainPlan::stages(),
            &mut (),
        );
    }

    fn drain_feed_with_stages(
        &mut self,
        tab_id: u64,
        wall_clock_ms: impl FnMut() -> i64,
        stages: impl IntoIterator<
            Item = quantick_chart_interaction::source_drain_plan::SourceDrainStage,
        >,
        observer: &mut dyn super::alerts::Observer,
    ) {
        let mut owners = TabDrain {
            tab: self,
            observer,
        };
        drain::drain_source(&mut owners, tab_id, stages, wall_clock_ms);
    }

    fn poll_history_publication(&mut self) {
        let mut ready = true;
        for pane in self.panes_mut() {
            ready &= pane.prepare_history();
        }
        if self.panes().any(|(pane, _)| pane.history_failed()) {
            self.loading.set_active(LoadingTask::HistoryRebuild, false);
            self.loading.set_active(LoadingTask::History, false);
            self.run_session(None, Act::RebuildFailed);
            return;
        }
        let mut changed = false;
        let mut pending = false;
        for pane in self.panes_mut() {
            if ready {
                changed |= pane.install_history();
            }
            pending |= pane.history_pending();
        }
        // Pages held for a run in flight are not a rebuild yet.
        let rebuilding = pending && !self.core.session.history_reach_running();
        self.loading
            .set_active(LoadingTask::HistoryRebuild, rebuilding);
        if changed {
            self.refold_history_prefix();
        }
    }

    /// Take the newest feed notice, if the feed sent any this frame.
    ///
    /// Level-triggered rather than queued: only the latest state matters, and
    /// a burst of bridge output must not queue up cards to show one by one.
    /// A closed channel (a feed with nothing to report) simply yields nothing.
    pub fn drain_notices(&mut self) {
        self.link.drain_notices_at(metrics::wall_clock_ms());
    }

    /// The one rect the connection overlay covers: the whole canvas while nothing
    /// is charted, which then draws no panes; else every empty pane, so a time pane
    /// on venue candles stays visible. Empty panes that are not neighbours would
    /// cross a chart with bars as a union, so the overlay takes the largest of them.
    #[must_use]
    pub fn empty_panes_rect(&self) -> Option<egui::Rect> {
        if self.core.connection.overlay_owns_canvas() {
            return Some(self.canvas.last_canvas);
        }
        let empty = || {
            self.panes()
                .filter_map(|(p, _)| p.frame.area.filter(|_| p.slots() == 0))
        };
        let union = empty().reduce(egui::Rect::union);
        let largest = empty().min_by(|a, b| b.area().total_cmp(&a.area()));
        let crosses_a_chart = union.is_some_and(|whole| {
            self.panes().any(|(pane, _)| {
                pane.slots() > 0 && pane.frame.area.is_some_and(|rect| rect.intersects(whole))
            })
        });
        if crosses_a_chart { largest } else { union }
    }

    /// This tab's own judgement about a feed that has stopped delivering, or
    /// `None` while it is merely slow. The judgement is the link's; the tab
    /// supplies the provider, its name and the tape's age.
    #[must_use]
    pub fn stall_at(&self, config: &AppConfig, now_ms: i64) -> Option<Stall> {
        let provider = config.provider_of(&self.core.feed_id)?;
        let name = self.core.feed_display_name(config);
        let transport = self.capabilities(config).transport;
        let age = self.tape_age_at(now_ms);
        self.link.stall_at(provider, name, transport, age, now_ms)
    }

    /// Deterministic half of live ingestion: `received_at_ms` is the UI's epoch
    /// observation time, supplied explicitly so tests never wait on a clock.
    ///
    /// The transport observation is the window's; what the trade does to the
    /// bars, the tape and the indicators is the pane's.
    #[cfg(test)]
    pub fn ingest_live_trade_at(&mut self, trade: &Trade, received_at_ms: i64) {
        self.ingest_live_trade_observed(trade, received_at_ms, &mut ());
    }

    fn ingest_live_trade_observed(
        &mut self,
        trade: &Trade,
        received_at_ms: i64,
        observer: &mut dyn super::alerts::Observer,
    ) {
        self.ingest_live_trade_with_stages(
            trade,
            received_at_ms,
            LiveTradePlan::stages(),
            metrics::wall_clock_ms,
            observer,
        );
    }

    fn ingest_live_trade_with_stages(
        &mut self,
        trade: &Trade,
        received_at_ms: i64,
        stages: impl IntoIterator<Item = LiveTradeStage>,
        clock: impl FnMut() -> i64,
        observer: &mut dyn super::alerts::Observer,
    ) {
        super::alerts::observe_alert_lifecycle(self, observer);
        self.link.observe_live_trade(received_at_ms, trade);
        // The simulator taps the same per-trade point the bar engine does, so
        // paper trading works identically on a live feed and a replay — and on
        // a tab the user is not looking at, whose position keeps marking
        // against its own tape.
        let core = &mut self.core;
        let source = TabCore::alert_source(&core.active, Self::replay_path(&self.link));
        let mut owners = LiveTradeOwners {
            alarms: core.alarm_labels.on(source, &core.symbol),
            paper: &mut self.paper,
            flow: &mut self.flow_pane,
            context: &mut self.time_panes,
            observer,
            received_at_ms,
        };
        (core.market).execute_live_trade(trade, stages, &mut owners, clock);
    }

    /// Drain a bounded number of synchronized depth events. The separate
    /// channel and budget ensure heatmap work cannot block candle ingestion.
    pub fn drain_book_feed(&mut self) {
        self.drain_book_feed_with_clock(metrics::wall_clock_ms);
    }

    /// Clock-injected depth drain; a burst handled by one UI frame has one
    /// observation time, matching the trade-side metric and avoiding O(n)
    /// system-clock reads.
    pub fn drain_book_feed_with_clock(&mut self, wall_clock_ms: impl FnMut() -> i64) {
        let mut owners = TabDrain {
            tab: self,
            observer: &mut (),
        };
        drain::drain_book(&mut owners, BOOK_DRAIN_BUDGET, wall_clock_ms);
    }

    /// How old the newest event on the tape is, right now; see
    /// [`FeedLink::tape_age_at`](quantick_feed::FeedLink::tape_age_at).
    pub fn tape_age_at(&self, now_ms: i64) -> Option<i64> {
        self.link.tape_age_at(self.tape().last_event_ms(), now_ms)
    }

    /// Data-honesty label for how each print is known, and its hover, on the
    /// running feed rather than the still-uncommitted selection
    /// ([`AppConfig::print_note`]).
    pub fn side_note(&self, config: &AppConfig) -> Option<(String, Option<String>)> {
        let traded = self.capabilities(config).traded_volume;
        config.print_note(&self.core.active.0, self.link.replay_side_note(), traded)
    }

    /// Make a recorded session the chart's source
    /// ([`SourceCommand::OpenRecording`]); the live selection is untouched.
    pub fn open_replay(&mut self, config: &AppConfig, request: quantick_feed::ReplayRequest) {
        let open = SourceCommand::OpenRecording(request);
        let _ = super::source_owners::execute(self, config, open, &mut feed::spawn_live);
    }

    /// Leave replay and put the live feed back; `None` when none was playing.
    pub fn close_replay(&mut self, config: &AppConfig) -> Option<()> {
        let close = SourceCommand::CloseRecording;
        (super::source_owners::execute(self, config, close, &mut feed::spawn_live).applied())
            .then_some(())
    }

    /// Respawn the transport and keep everything the chart has built
    /// ([`SourceCommand::Reconnect`]). Returns whether the feed was really
    /// respawned: a caller told `true` when nothing happened is the
    /// inferred-versus-observed lie the honesty rule forbids.
    pub fn reconnect_feed(&mut self, config: &AppConfig) -> bool {
        self.reconnect_feed_with_spawn(config, &mut feed::spawn_live)
    }

    pub(crate) fn reconnect_feed_with_spawn(
        &mut self,
        config: &AppConfig,
        spawn: &mut super::LiveFeedSpawn<'_>,
    ) -> bool {
        (super::source_owners::execute(self, config, SourceCommand::Reconnect, spawn)).applied()
    }

    /// Throw the timeline away and rebuild it from zero
    /// ([`SourceCommand::Reload`]): what a restart costs, a flattened
    /// position and disarmed strategies included. Returns whether the chart
    /// was really rebuilt.
    pub fn reload_feed(&mut self, config: &AppConfig) -> bool {
        self.reload_feed_with_spawn(config, &mut feed::spawn_live)
    }

    pub(crate) fn reload_feed_with_spawn(
        &mut self,
        config: &AppConfig,
        spawn: &mut super::LiveFeedSpawn<'_>,
    ) -> bool {
        (super::source_owners::execute(self, config, SourceCommand::Reload, spawn)).applied()
    }
}

/// What carrying out one session act did to the tab.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SessionRun {
    /// One bit per pane address whose prefix changed. An installed prefix
    /// rebuilds that pane's indicators, and only that pane's: a caller may skip
    /// a second rebuild of a pane it finds here, never of the pane beside it.
    pub rebuilt_panes: u32,
    /// Whether a request reached the feed.
    pub sent: bool,
    /// Why the act changed nothing, when it did not.
    pub refused: Option<Refusal>,
}

/// What one run is judged on, fixed across its acknowledgements and resumes.
#[derive(Clone, Copy)]
struct Judged<'c> {
    config: Option<&'c AppConfig>,
    capabilities: FeedCapabilities,
    now: Instant,
}

/// The shell half of the session bus: every entry into reaching back — the
/// History press and cancel of every surface, the drain, a hook — is one
/// [`Tab::run_session`], and this carries out what the session decides.
impl Tab {
    /// Hand the session `act` now, and carry out what it decides.
    pub fn run_session(&mut self, config: Option<&AppConfig>, act: Act<'_>) -> SessionRun {
        self.run_session_at(config, act, Instant::now())
    }

    /// [`Self::run_session`], told the time. Without a `config` the act is
    /// judged on the feed's own capabilities. The per-frame `MirrorPolicy` and
    /// `PollCandles` need the config; the drain's `HistoryPage`,
    /// `CandleReply` and `OpeningFill` are judged without one.
    pub fn run_session_at(
        &mut self,
        config: Option<&AppConfig>,
        act: Act<'_>,
        now: Instant,
    ) -> SessionRun {
        let feed = *self.link.feed_capabilities.borrow();
        let capabilities = config.map_or(feed, |config| self.capabilities(config));
        let mut run = SessionRun::default();
        let judged = Judged {
            config,
            capabilities,
            now,
        };
        self.carry_out_session(judged, act, &mut run);
        run
    }

    /// Dispatch `act`, then carry out each effect in order: a feed request's
    /// acknowledgement, with its own effects, before the ones behind it, and
    /// a resumed act judged against the tab the effects ahead of it left.
    fn carry_out_session(&mut self, judged: Judged<'_>, act: Act<'_>, run: &mut SessionRun) {
        let effects = match self.dispatch_session(judged, act) {
            Ok(effects) => effects,
            Err(refusal) => {
                run.refused = Some(refusal);
                return;
            }
        };
        for effect in effects {
            match effect {
                Effect::Feed(request) => {
                    let delivery = self.deliver(request);
                    run.sent |= delivery == Delivery::Sent;
                    self.carry_out_session(judged, Act::FeedAck { request, delivery }, run);
                }
                Effect::Resume(resume) => self.carry_out_session(judged, Act::Resume(resume), run),
                Effect::InstallPrefix {
                    pane,
                    bars,
                    lead,
                    covers_seam,
                    seam,
                } => {
                    let changed = self.pane_at_mut(pane).is_some_and(|target| {
                        target.install_venue_history(bars, lead, covers_seam, seam)
                    });
                    run.rebuilt_panes |= u32::from(changed) << pane;
                }
                Effect::HoldPages(held) => {
                    self.panes_mut().for_each(|pane| pane.hold_history(held))
                }
                Effect::RetryRebuilds => {
                    for pane in self.panes_mut() {
                        pane.retry_history();
                    }
                }
                Effect::Wait(wait, change) => {
                    let task = match wait {
                        Wait::VenueCandles => LoadingTask::VenueHistory,
                        Wait::OlderTrades => LoadingTask::History,
                    };
                    match change {
                        WaitChange::Begin => self.loading.begin(task),
                        WaitChange::End => self.loading.end(task),
                        WaitChange::Clear => self.loading.set_active(task, false),
                    }
                }
            }
        }
    }

    /// One dispatch, judged against the tab as it stands.
    fn dispatch_session(
        &mut self,
        judged: Judged<'_>,
        act: Act<'_>,
    ) -> Result<Vec<Effect>, Refusal> {
        let panes = pane_views(&self.flow_pane, &self.time_panes);
        let tab = TabView {
            symbol: &self.core.symbol,
            capabilities: judged.capabilities,
            feed_pages: self.link.feed_capabilities.borrow().history_paging,
            panes: &panes,
            tape: self.flow_pane.series.state.trades(),
            history_wait: self.loading.is_active(LoadingTask::History),
            outages: &|| self.link.seams.outages(),
            provider: judged
                .config
                .and_then(|config| config.provider_of(&self.core.feed_id)),
            page_step: self.core.history_step,
            reach_bounds: judged
                .config
                .map(|config| config.history.reach_bounds())
                .unwrap_or_default(),
        };
        self.core
            .session
            .dispatch(Msg { act, tab: &tab }, judged.now)
    }

    /// Send one request the session phrased, and say what the channel did.
    fn deliver(&mut self, request: FeedRequest) -> Delivery {
        let command = match request {
            FeedRequest::Candles { ask, .. } => FeedCommand::FetchOhlcv {
                interval_ms: ask.interval_ms,
                span_ms: ask.span_ms,
                slice_ms: ask.slice_ms,
                before_ms: ask.before_ms,
            },
            FeedRequest::OlderTrades { count } => FeedCommand::LoadOlder { count },
        };
        match self.link.commands.try_send(command) {
            Ok(()) => Delivery::Sent,
            Err(mpsc::error::TrySendError::Full(_)) => Delivery::Busy,
            Err(mpsc::error::TrySendError::Closed(_)) => Delivery::Gone,
        }
    }

    /// Load back to `reach` (begin now, or queue behind the opening fill) and
    /// say what this press did; the reach menu and `feed.history.load` press
    /// here via `TabsMut::press_history`, the main click via `request_older_history`.
    pub fn load_history(&mut self, config: &AppConfig, reach: HistoryReach) -> Press {
        self.run_session(Some(config), Act::PressHistory(reach));
        self.core
            .session
            .last_press()
            .unwrap_or(Press::AlreadyRunning)
    }

    /// Stop the run, keep what arrived, say what stopped: toolbar, Escape, `feed.history.cancel`.
    pub fn cancel_history(&mut self) -> Cancelled {
        self.run_session(None, Act::CancelHistory);
        self.core
            .session
            .last_cancel()
            .unwrap_or(Cancelled::Nothing)
    }

    /// Whether asking for older candles could get the trader anything, and
    /// when it could not, which of the reasons it is.
    #[must_use]
    pub fn older_candles(&self, capabilities: FeedCapabilities) -> OlderCandles {
        let panes = pane_views(&self.flow_pane, &self.time_panes);
        self.core.session.older_candles(capabilities, &panes)
    }

    /// Drop the note once it has had its
    /// [`quantick_session::HISTORY_NOTE_LINGER`].
    pub fn expire_history_note(&mut self, now: Instant) {
        if self.core.session.history_note().is_some() {
            self.run_session_at(None, Act::ExpireNote, now);
        }
    }

    /// Rebuild every pane's prefix from the candles held; reports which changed.
    pub(crate) fn refold_history_prefix(&mut self) -> SessionRun {
        self.run_session(None, Act::Refold)
    }

    /// The main click: load back to this tab's last target (yesterday until
    /// it has pressed), as `QUANTICK_LOAD_OLDER` presses it.
    #[cfg(any(feature = "scenario-harness", test))]
    pub fn request_older_history(&mut self, config: &AppConfig) -> Press {
        self.run_session(Some(config), Act::PressMainHistory);
        self.core
            .session
            .snapshot()
            .last_press
            .unwrap_or(Press::AlreadyRunning)
    }

    /// Put one sentence about the last press where the trader is looking.
    #[cfg(any(feature = "scenario-harness", test))]
    pub(crate) fn raise_history_note(&mut self, text: impl Into<String>) {
        self.run_session(None, Act::RaiseNote(text.into()));
    }

    /// Hand the tab one candle-history reply directly, as the feed drain does:
    /// the `QUANTICK_VENUE_HISTORY_DEMO` hook's one door in.
    #[cfg(any(feature = "drawing-harness", feature = "scenario-harness", test))]
    pub fn deliver_ohlcv_slice(
        &mut self,
        tab_id: u64,
        interval_ms: i64,
        bars: Vec<quantick_engine::Bar>,
        slice: quantick_feed::OhlcvSlice,
    ) {
        let act = Act::DeliverCandles {
            tab_id,
            interval_ms,
            bars,
            slice,
        };
        self.run_session(None, act);
    }
}
