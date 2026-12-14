//! The feed's life: switching it, draining it, and losing and regaining it.
//!
//! A tab's connection to a market from the moment it is chosen to the moment
//! it is replaced. Choosing and re-choosing a source (with the depth capture
//! and the presets that follow a switch), the per-frame drains that move
//! trades and depth events into the panes, and the recovery paths — replay
//! opened and closed, a reconnect, a reload, a gap marked where market time
//! has no print. Written against the `FeedEvent` channel alone, so a replay
//! and a live venue take the same path through it.

use crate::scene_painter::EguiRect;
use std::time::Instant;

use eframe::egui;
use quantick_chart_interaction::live_trade_plan::{LiveTradePlan, LiveTradeStage};
use quantick_chart_interaction::tab_drain_plan::{TabDrainPlan, TabDrainStage};
use tokio::sync::mpsc;

use super::{BOOK_DRAIN_BUDGET, CanvasLayout, HistoryPolicy, Tab};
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
use quantick_session::pane_stack::PaneStackMut;
use quantick_session::tab_core::book::{self, BookCommand, BookFacts, BookOwners};
use quantick_session::tab_core::bus::{self, BusOwners, BusParts, Judged, SessionRun};
use quantick_session::tab_core::drain::{self, DepthPull, DrainOwners, DrainParts, DrainReset};
use quantick_session::tab_core::source::{SourceCommand, SourceOutcome};
use quantick_session::{Act, Delivery, FeedRequest, OlderCandles, Wait, WaitChange};
use quantick_stores::bubble_asset_store::{AssetBinding, SharedAssetBubbles};
use quantick_ui_model::pane_live_trade::StackPrint;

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
    fn history_rebuild_failed(&mut self) {
        self.tab
            .loading
            .set_active(LoadingTask::HistoryRebuild, false);
        self.tab.loading.set_active(LoadingTask::History, false);
    }
    fn history_rebuilding(&mut self, rebuilding: bool) {
        (self.tab.loading).set_active(LoadingTask::HistoryRebuild, rebuilding);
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
        let judged = Judged::new(None, &self.core.feed_id, capabilities, Instant::now());
        let act = Act::LoadOlderCandles { tab_id };
        bus::carry_out(&mut TabBus { tab: self }, judged, act).sent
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

/// The window's half of book capture ([`book::BookOwners`]): the feed's
/// command channel and the tape.
struct TabBook<'a> {
    link: &'a mut feed::FeedLink,
    tape: &'a mut crate::orderflow_view::OrderflowView,
}

impl BookOwners for TabBook<'_> {
    fn capturing(&self) -> bool {
        self.tape.enabled()
    }
    fn epoch(&mut self) -> &mut u64 {
        &mut self.link.book.capture_epoch
    }
    fn send(&mut self, command: BookCommand) -> Delivery {
        let command = match command {
            BookCommand::SetCapture {
                enabled,
                initial_generation,
            } => FeedCommand::SetBookCapture {
                enabled,
                initial_generation,
            },
            BookCommand::Restart { initial_generation } => {
                FeedCommand::RestartBookCapture { initial_generation }
            }
        };
        match self.link.commands.try_send(command) {
            Ok(()) => Delivery::Sent,
            Err(mpsc::error::TrySendError::Full(_)) => Delivery::Busy,
            Err(mpsc::error::TrySendError::Closed(_)) => Delivery::Gone,
        }
    }
    fn set_enabled(&mut self, enabled: bool, generation: u64) {
        self.tape.set_enabled(enabled, generation);
    }
    fn accept_restart(&mut self, generation: u64) {
        self.tape.accept_capture_grouping_restart(generation);
    }
    fn reject_restart(&mut self, reason: &'static str) {
        self.tape.reject_capture_grouping_restart(reason);
    }
}

impl Tab {
    /// Allocate a capture generation ([`book::next_generation`]).
    pub fn next_book_generation(&mut self) -> u64 {
        book::next_generation(&mut self.link.book.capture_epoch)
    }

    /// Run `judge` on this tab's [`BookFacts`]; `supported` is read only
    /// when a config is given.
    fn judge_book(
        &mut self,
        config: Option<&AppConfig>,
        judge: impl FnOnce(BookFacts<'_>, &mut TabBook<'_>),
    ) {
        let supported = config.is_some_and(|config| self.capabilities(config).book_capture);
        let Tab {
            core,
            link,
            flow_pane,
            ..
        } = self;
        let facts = BookFacts {
            supported,
            feed: &core.feed_id,
            symbol: &core.symbol,
        };
        // The flow pane is built with a tape and never drops it.
        let Some(tape) = flow_pane.orderflow.as_mut() else {
            return;
        };
        judge(facts, &mut TabBook { link, tape });
    }

    /// Keep the recorder running for any feed that can stream depth
    /// ([`book::ensure`]).
    pub fn ensure_book_capture(&mut self, config: &AppConfig) {
        self.judge_book(Some(config), |facts, tab| book::ensure(facts, tab));
    }

    /// Restart capture after a grouping change ([`book::restart`]).
    pub fn restart_book_capture(&mut self) {
        self.judge_book(None, |facts, tab| book::restart(facts, tab));
    }

    /// Stream the selection when it differs from what runs
    /// ([`SourceCommand::Switch`]), answering the source owner's outcome.
    pub fn maybe_switch_feed(&mut self, config: &AppConfig) -> SourceOutcome {
        let switch = SourceCommand::Switch;
        super::source_owners::execute(self, config, switch, &mut feed::spawn_live)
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
                    self.paper.follow_feed(self.core.declared_sync(config));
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
        let area = |pane: &crate::pane::ChartPane| pane.frame.area.map(EguiRect::egui);
        let empty = || {
            self.panes()
                .filter_map(|(p, _)| area(p).filter(|_| p.slots() == 0))
        };
        let union = empty().reduce(egui::Rect::union);
        let largest = empty().min_by(|a, b| b.area().total_cmp(&a.area()));
        let crosses_a_chart = union.is_some_and(|whole| {
            self.panes().any(|(pane, _)| {
                pane.slots() > 0 && area(pane).is_some_and(|rect| rect.intersects(whole))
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
        let mut owners = StackPrint {
            alarms: core.alarm_labels.on(source, &core.symbol),
            paper: &mut self.paper,
            stack: PaneStackMut {
                flow: &mut self.flow_pane,
                context: &mut self.time_panes,
            },
            observer,
            received_at_ms,
            drawings_key: |pane| pane.layout.drawings_key.as_ref(),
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

    /// Tell this tab's connection state what the frame found.
    pub(crate) fn observe_connection(
        &mut self,
        config: &AppConfig,
        now_ms: i64,
        stall: Option<&Stall>,
    ) {
        use quantick_chart::connection_state::{ConnectionFacts, Transport, Verdict};
        use quantick_feed::{FeedConnectionState, FeedNotice};
        let report = crate::feed_notice::report(&self.link.notice, stall)
            .filter(crate::feed_notice::Report::is_offline);
        let verdict = match (&self.link.notice, report) {
            (_, None) => Verdict::None,
            (FeedNotice::Attention { headline, .. }, Some(_)) => Verdict::Failed {
                provider_says: Some(headline),
            },
            (_, Some(report)) if report.needs_user => Verdict::Failed {
                provider_says: None,
            },
            (_, Some(_)) => Verdict::Quiet,
        };
        let mut empty_pane = false;
        let mut any_bars = false;
        for (pane, _) in self.panes() {
            let slots = pane.slots();
            any_bars |= slots > 0;
            empty_pane |= slots == 0 && pane.frame.area.is_some();
        }
        let capabilities = self.capabilities(config);
        let facts = ConnectionFacts {
            now_ms,
            symbol: &self.core.symbol,
            attached_ms: self.link.feed_attached_ms,
            timeline_generation: self.core.session.timeline_generation(),
            has_transport: capabilities.transport,
            transport: match self.link.feed_connection {
                FeedConnectionState::Connecting => Transport::Connecting,
                FeedConnectionState::Reconnecting => Transport::Reconnecting,
                FeedConnectionState::Connected => Transport::Connected,
            },
            verdict,
            live_trades: self.link.live_trades,
            empty_pane,
            any_bars,
            flow_bars: self.flow_pane.slots() > 0,
            book: self.tape().connection_book(),
            fraction: None,
        };
        self.core.connection.observe(&facts, &self.loading);
        let feed = self.core.connection.state();
        self.tape_mut().observe_market(feed);
        let spoken = self.core.connection.spoken_link(now_ms);
        let (view, state) = (
            self.flow_pane.core.orderflow.as_mut(),
            &self.flow_pane.core.series.state,
        );
        if let Some(view) = view {
            view.hold_tape_window(spoken, state);
        }
    }
}

struct TabBus<'a> {
    tab: &'a mut Tab,
}

/// The shell half of the session bus: what only the window can read or do.
impl BusOwners for TabBus<'_> {
    type Pane = crate::pane::ChartPane;
    type Drawing = crate::drawings::DrawingId;
    fn parts(&mut self) -> BusParts<'_, Self::Pane, Self::Drawing> {
        let Tab {
            core,
            link,
            flow_pane,
            time_panes,
            ..
        } = &mut *self.tab;
        BusParts {
            core,
            stack: PaneStackMut {
                flow: flow_pane,
                context: time_panes,
            },
            seams: &link.seams,
            first_visible,
        }
    }
    fn feed_pages(&self) -> bool {
        self.tab.link.feed_capabilities.borrow().history_paging
    }
    fn history_wait(&self) -> bool {
        self.tab.loading.is_active(LoadingTask::History)
    }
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
        match self.tab.link.commands.try_send(command) {
            Ok(()) => Delivery::Sent,
            Err(mpsc::error::TrySendError::Full(_)) => Delivery::Busy,
            Err(mpsc::error::TrySendError::Closed(_)) => Delivery::Gone,
        }
    }
    fn wait(&mut self, wait: Wait, change: WaitChange) {
        let task = match wait {
            Wait::VenueCandles => LoadingTask::VenueHistory,
            Wait::OlderTrades => LoadingTask::History,
        };
        match change {
            WaitChange::Begin => self.tab.loading.begin(task),
            WaitChange::End => self.tab.loading.end(task),
            WaitChange::Clear => self.tab.loading.set_active(task, false),
        }
    }
}

/// The first slot the last frame drew on `pane`.
fn first_visible(pane: &crate::pane::ChartPane) -> Option<usize> {
    pane.visible_slots().map(|(start, _)| start)
}

/// See [`bus`] for the contract.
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
        let judged = Judged::new(config, &self.core.feed_id, capabilities, now);
        bus::carry_out(&mut TabBus { tab: self }, judged, act)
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
        let panes = self.stack().views(first_visible);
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
