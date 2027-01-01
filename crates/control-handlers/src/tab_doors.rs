//! The session tab as every control scope reads and changes it: each
//! scope's tab trait, implemented once for [`Tab`] over any shell.
//!
//! Contract: a tab answers here from its own state. The few reads that need
//! the window's paint or its launch go through [`TabHooks`], which the
//! window's shell implements; nothing else here names the window. Owner:
//! `quantick_control_handlers`.

use std::borrow::Borrow as _;

use quantick_chart::loading::LoadingTracker;
use quantick_chart::state::{BarConfiguration, SpecSelector};
use quantick_chart_interaction::pane::PaneSide;
use quantick_control::annotation::PaneSideDto;
use quantick_control::envelope::ActorKind;
use quantick_control_host::wire::CanvasLayoutDto;
use quantick_drawings::DrawingId;
use quantick_paper::report::chart_trades::ChartPick;
use quantick_replay::recorder::{DealRecordingAction, DealRecordingError, RecordingView};
use quantick_session::pane_flow::OrderflowPane;
use quantick_session::pane_layers::FlowLayers;
use quantick_session::script_strategies::ScriptRuntime;
use quantick_session::strategy_reading::ArmedReading;
use quantick_session::tab::Tab;
use quantick_session::tab::layout;
use quantick_session::tab_core::source::SourceOutcome;
use quantick_session::tab_shell::TabShell;
use quantick_session::{Act, HistoryAct, HistoryOutcome, SessionSnapshot};
use quantick_sources::candles::OlderCandles;
use quantick_sources::recovery::Recovery;
use quantick_sources::sync::Desync;
use quantick_sources::timing::FeedLatency;
use quantick_stores::config::AppConfig;
use quantick_stores::footprint_config::FootprintConfig;
use quantick_workspace::arrangement_document::DeclaredLayout;
use quantick_workspace::canvas_layout::{CanvasLayout, LayoutPreset, ResizeContextPair};

use crate::analysis::{AnalysisPane, AnalysisTab, drawing_selection};
use crate::attention::MarkTab;
use crate::chart::tab_pane::PaneRead;
use crate::chart::{ChartTab, ChartTabPane};
use crate::chart_context::ArmedTab;
use crate::contract_roll::AutoRoll;
use crate::deal_recorder::DealRecorder;
use crate::health::{HealthTab, PaneHealthRead};
use crate::layout::{CanvasReading, LayoutTab};
use crate::market_tab::{FeedSelection, MarketTab, RecoveredFeed};
use crate::orderflow::{
    OpeningScaleSnapshot, OrderflowEngine, OrderflowPane as OrderflowPanePort, OrderflowPaneEntry,
};
use crate::owner_fault::OwnerFault;
use crate::script_strategy::ScriptTab;
use crate::semantic::SelectionIdentity;
use crate::session::{ReplayReading, SessionTab};
use crate::tabs::pane_side_dto;
use crate::trade::TradeDesk;
use crate::workspace::{WorkspacePaneRead, WorkspaceScopeTab, WorkspaceTabReading};
use quantick_control::wire::{WireU64, unavailable};
use quantick_control_wire::health::{DrainTimeSnapshot, FeedIntegritySnapshot};
use quantick_control_wire::interaction::{CursorSnapshot, SelectionSnapshot};

/// The reads a tab's control scopes need from the shell it runs in: what
/// its last paint laid out, and where the launch keeps its files.
pub trait TabHooks: TabShell + Sized {
    /// What is under the pointer on `tab`, whose stable id is `tab_id`.
    fn cursor_snapshot(tab: &Tab<Self>, tab_id: u64, config: &AppConfig) -> CursorSnapshot;
    /// The strategy library folder the launch named, if it named one.
    fn strategy_library() -> Option<&'static str>;
    /// The engine JavaScript alarms and strategies run on; a shell without
    /// one refuses `.js` scripts with that reason.
    fn script_runtime() -> Option<&'static dyn ScriptRuntime> {
        None
    }
}

/// The wire's word for `layout`: a registry entry reads as its nearest word.
#[must_use]
pub fn layout_dto(layout: CanvasLayout) -> CanvasLayoutDto {
    match layout {
        CanvasLayout::Single => CanvasLayoutDto::Flow,
        CanvasLayout::Time => CanvasLayoutDto::Time,
        CanvasLayout::TimeAndFlow => CanvasLayoutDto::TimeAndFlow,
        CanvasLayout::TimeTimeAndFlow => CanvasLayoutDto::TimeTimeAndFlow,
        CanvasLayout::Preset(preset) => layout_dto(DeclaredLayout::nearest(preset).into()),
    }
}

impl<S: TabHooks> MarketTab for Tab<S> {
    fn market(&self) -> FeedSelection {
        FeedSelection {
            feed_id: self.core.active.0.clone(),
            symbol: self.core.active.1.clone(),
            replay: self.link.replay.is_some(),
        }
    }
    fn switch_market(&mut self, config: &AppConfig, feed_id: &str, symbol: &str) -> SourceOutcome {
        self.core.select(feed_id, symbol);
        self.maybe_switch_feed(config)
    }
    fn paper_open(&self) -> bool {
        !self.paper.is_flat()
    }
    fn leave_block(&self) -> Option<String> {
        self.paper.account().borrow().leave_block()
    }
    fn unlisted(&self) -> Option<String> {
        self.link.notice.unlisted_symbol().map(str::to_owned)
    }
    fn roll_memory(&mut self) -> &mut AutoRoll {
        &mut self.link.auto_roll
    }
    fn recover(&mut self, config: &AppConfig, recovery: Recovery) -> RecoveredFeed {
        let respawned = match recovery {
            Recovery::Reconnect => self.reconnect_feed(config),
            Recovery::Reload => self.reload_feed(config),
        };
        RecoveredFeed {
            symbol: self.core.symbol.clone(),
            respawned,
        }
    }
    fn pages_history(&self, config: &AppConfig) -> bool {
        self.capabilities(config).history_paging
    }
    fn history(&mut self, config: &AppConfig, act: HistoryAct) -> HistoryOutcome {
        match act {
            HistoryAct::Press(reach) => HistoryOutcome::Pressed(self.load_history(config, reach)),
            HistoryAct::Cancel => HistoryOutcome::Cancelled(self.cancel_history()),
        }
    }
    fn load_older_candles(&mut self, config: &AppConfig, tab_id: u64) -> (bool, OlderCandles) {
        let run = self.run_session(Some(config), Act::LoadOlderCandles { tab_id });
        (run.sent, self.older_candles(self.capabilities(config)))
    }
    fn session(&self) -> SessionSnapshot {
        self.core.session.snapshot()
    }
    fn script_tab(&mut self) -> Option<ScriptTab<'_>> {
        let panes = std::iter::once(&self.flow_pane).chain(&self.time_panes);
        let panes = panes.map(|pane| (pane.id, pane.series_read(), &pane.drawings));
        Some(ScriptTab::lend(
            &mut self.core.market.strategies,
            S::strategy_library(),
            S::script_runtime(),
            panes,
        ))
    }
}

impl<S: TabHooks> ChartTab for Tab<S>
where
    S::Flow: FlowLayers,
{
    fn chart_market(&self) -> (&str, &str) {
        (&self.core.feed_id, &self.core.symbol)
    }
    fn market_clock_ms(&self) -> Option<i64> {
        self.tape().market_now_ms()
    }
    /// Each pane read against where the last frame drew it.
    fn visit_chart_panes(&self, config: &AppConfig, visit: &mut dyn FnMut(ChartTabPane<'_>)) {
        let (focused, drawn) = (self.focused_side(), self.drawn_panes());
        for (pane, side) in self.panes() {
            visit(ChartTabPane {
                side: pane_side_dto(side),
                pane_index: side.index(),
                drawn: drawn.shows(side),
                focused: focused == side,
                pane: &PaneRead {
                    tab: self,
                    pane,
                    config,
                },
            });
        }
    }
}

impl<S: TabShell> DealRecorder for Tab<S> {
    fn replaying(&self) -> bool {
        self.link.replay.is_some()
    }
    fn recorded_symbol(&self) -> &str {
        &self.core.symbol
    }
    fn recorder_view(&self) -> Option<RecordingView> {
        self.deal_recording_view()
    }
    /// Through [`quantick_session::tab_core::deals::TabDeals::try_execute`]:
    /// the outcome carried out as the button's is.
    fn act_on_recorder(
        &mut self,
        action: DealRecordingAction,
        now_ms: i64,
    ) -> Result<(), DealRecordingError> {
        let outcome = self.deals().try_execute(action, now_ms)?;
        self.carry_out_deal(outcome);
        Ok(())
    }
}

impl<S: TabShell> HealthTab for Tab<S> {
    fn feed_integrity(&self) -> FeedIntegritySnapshot {
        crate::health::feed_integrity_snapshot(self.link.feed_integrity)
    }
    fn loading(&self) -> &LoadingTracker {
        &self.loading
    }
    fn arrival_latency_ms(&self) -> Option<i64> {
        self.link.trade_arrival_ms()
    }
    fn latency_split(&self) -> Option<FeedLatency> {
        self.link.latency_split()
    }
    fn drain_time(&self) -> Option<DrainTimeSnapshot> {
        self.link
            .drain_time
            .summary()
            .map(crate::health::drain_time_snapshot)
    }
    fn trade_gate(&self) -> Option<&Desync> {
        self.paper.trade_gate()
    }
    fn visit_panes(&self, visit: &mut dyn FnMut(&mut dyn Iterator<Item = PaneHealthRead<'_>>)) {
        visit(&mut self.panes().map(|(pane, side)| {
            let flow = pane.orderflow.as_deref();
            PaneHealthRead {
                pane_id: pane.id,
                side: pane_side_dto(side),
                indicators: &pane.indicators,
                orderflow: flow.map(|pane| &pane.published().health),
                frame_stages: flow.map_or_else(Vec::new, OrderflowPane::frame_stages),
                rebuilds: flow.map(|flow| &*flow.published().rebuilds),
            }
        }));
    }
}

impl<S: TabShell> LayoutTab for Tab<S> {
    fn reading(&self) -> CanvasReading {
        let (collapsed, flow_collapsed) = self.canvas.folds();
        CanvasReading {
            preset_id: self.canvas.layout.preset().id,
            pane_count: self.pane_count(),
            focused_pane: self.focused_side().index(),
            fraction: self.canvas.split_fraction,
            collapsed,
            flow_collapsed,
        }
    }
    fn has_pane(&self, pane: usize) -> bool {
        self.pane_at(pane).is_some()
    }
    fn focused_side(&self) -> PaneSide {
        Tab::focused_side(self)
    }
    fn last_canvas_width(&self) -> f32 {
        Tab::last_canvas_width(self)
    }
    fn pick_preset(&mut self, preset: &'static LayoutPreset) -> bool {
        layout::pick(self, preset)
    }
    fn set_split_fraction(&mut self, fraction: f32) -> bool {
        let changed = (self.canvas.split_fraction - fraction).abs() > f32::EPSILON;
        self.canvas.split_fraction = fraction;
        self.canvas.mirror_split(true);
        changed
    }
    fn set_context_collapsed(&mut self, collapsed: bool) -> bool {
        self.canvas.state.fold_context(collapsed)
    }
    fn flow_has_rail(&self) -> bool {
        let layout = self.canvas.layout;
        (layout.shows_flow() && layout.shows_time()) || self.canvas.state.has_flow_sides()
    }
    fn set_flow_collapsed(&mut self, collapsed: bool) -> bool {
        self.canvas.fold(true, collapsed)
    }
    fn shows(&self, side: PaneSide) -> bool {
        self.drawn_panes().shows(side)
    }
    fn focus(&mut self, side: PaneSide) -> bool {
        std::mem::replace(&mut self.focus, side) != side
    }
    fn bars_mut(&mut self, pane: usize) -> Option<&mut SpecSelector> {
        self.pane_at_mut(pane).map(|chart| &mut chart.spec)
    }
    fn set_pane_bar_spec(
        &mut self,
        pane: usize,
        spec: BarConfiguration,
    ) -> Result<bool, OwnerFault> {
        Tab::set_pane_bar_spec(self, pane, spec).map_err(|error| OwnerFault::new(error.to_string()))
    }
    fn resize_context_pair(
        &mut self,
        tab_id: u64,
        (upper_pane_id, lower_pane_id): (u64, u64),
        fraction: f32,
        actor: ActorKind,
    ) -> Option<Result<(f32, bool), OwnerFault>> {
        let (column, _) = self.canvas.context_column(&self.time_panes)?;
        let request = ResizeContextPair {
            upper_pane_id,
            lower_pane_id,
            wanted_y: (1.0 - fraction) * column.y + fraction * (column.y + column.h),
        };
        let result = self
            .canvas
            .resize_context_pair(tab_id, request, actor, &self.time_panes);
        Some(
            result
                .map(|done| (done.fraction, done.changed))
                .map_err(|error| OwnerFault::new(error.to_string())),
        )
    }
}

impl<S: TabShell> SessionTab for Tab<S>
where
    S::Desk: TradeDesk,
{
    fn symbol(&self) -> &str {
        &self.core.symbol
    }
    fn desk(&self) -> &dyn TradeDesk {
        &self.paper
    }
    fn replay(&self) -> Option<ReplayReading<'_>> {
        let link = self.link.replay.as_ref()?;
        let status = &link.status;
        Some(ReplayReading {
            session: &link.session,
            playing: status.playing,
            finished: status.finished,
            position_ms: status.position_ms,
            start_ms: status.start_ms,
            end_ms: status.end_ms,
            elapsed_ms: status.elapsed_ms(),
            progress: status.progress(),
            speed: status.speed,
            rewinds: status.rewinds,
            day_prints: link.day_prints(),
            result: link.result.as_ref(),
        })
    }
}

impl<S: TabShell> AnalysisTab for Tab<S> {
    fn analysis_panes(&self) -> Vec<AnalysisPane<'_>> {
        self.panes()
            .map(|(pane, side)| AnalysisPane::of(pane, side))
            .collect()
    }
}

impl<S: TabHooks> MarkTab for Tab<S> {
    fn cursor_snapshot(&self, tab_id: u64, config: &AppConfig) -> CursorSnapshot {
        S::cursor_snapshot(self, tab_id, config)
    }
}

impl<S: TabShell> ArmedTab for Tab<S> {
    fn armed_on(&self, pane_id: u64) -> Vec<ArmedReading<DrawingId>> {
        self.core.market.strategies.readings(pane_id)
    }
}

impl<S: TabShell> WorkspaceScopeTab for Tab<S> {
    fn workspace_reading(&self) -> WorkspaceTabReading<'_> {
        let focused = self.focused_side();
        WorkspaceTabReading {
            label: self.core.chip_label(),
            feed_id: &self.core.feed_id,
            symbol: &self.core.symbol,
            layout: layout_dto(self.canvas.layout),
            focused_side: pane_side_dto(focused),
            focused_index: focused.index(),
            split_fraction: self.canvas.split_fraction,
            folds: self.canvas.folds(),
            context_toggle: self.canvas.context_toggle(),
            canvas: crate::canvas::view(&self.canvas.state, self.canvas.drawn()),
        }
    }
    fn visit_panes(&self, visit: &mut dyn FnMut(&mut dyn Iterator<Item = WorkspacePaneRead>)) {
        let drawn = self.drawn_panes();
        visit(&mut self.panes().map(|(pane, side)| WorkspacePaneRead {
            pane_id: pane.id,
            side: pane_side_dto(side),
            index: side.index(),
            drawn: drawn.shows(side),
            collapsed: self.canvas.pane_collapsed(side),
        }));
    }
    fn history_reach_running(&self) -> bool {
        self.core.session.history_reach_running()
    }
}

struct OrderflowPaneRead<'a, S: TabShell> {
    tab: &'a Tab<S>,
    pane: &'a S::Pane,
    window: &'a FootprintConfig,
}

impl<S: TabShell> OrderflowPanePort for OrderflowPaneRead<'_, S> {
    fn pane_id(&self) -> u64 {
        self.pane.id
    }
    fn footprint_visible(&self) -> bool {
        self.pane.presentation.footprint.visible
    }
    fn footprint_overridden(&self) -> bool {
        self.pane.presentation.footprint.config.is_own()
    }
    fn footprint_config(&self) -> &FootprintConfig {
        self.pane.presentation.footprint.config.resolve(self.window)
    }
    fn footprint_words(&self) -> Option<&quantick_chart::footprint_legend::FootprintWords> {
        self.pane.presentation.footprint.lod.words.as_ref()
    }
    fn opening_scale(&self) -> OpeningScaleSnapshot {
        let view = self.pane.orderflow.as_ref();
        OpeningScaleSnapshot {
            tape: view.map(|v| v.cached_config().volume_dots.ignore_opening_burst_in_scale),
            candle: view.is_some_and(|view| view.ignore_flow_opening()),
        }
    }
    fn tape_age_at(&self, now_ms: i64) -> Option<i64> {
        self.tab.tape_age_at(now_ms)
    }
    fn engine(&self) -> Option<&dyn OrderflowEngine> {
        self.pane
            .orderflow
            .as_ref()
            .map(|view| &**view as &dyn OrderflowEngine)
    }
}

/// Hand `visit` `tab`'s panes in its order, each read against `window`.
pub fn visit_orderflow_panes<S: TabShell>(
    tab: &Tab<S>,
    window: &FootprintConfig,
    visit: impl FnOnce(&[OrderflowPaneEntry<'_>]),
) {
    let panes: Vec<(PaneSideDto, OrderflowPaneRead<'_, S>)> = tab
        .panes()
        .map(|(pane, side)| (pane_side_dto(side), OrderflowPaneRead { tab, pane, window }))
        .collect();
    let entries: Vec<OrderflowPaneEntry<'_>> = panes
        .iter()
        .map(|(side, pane)| OrderflowPaneEntry { side: *side, pane })
        .collect();
    visit(&entries);
}

/// Zero-allocation identity of the active tab's selection.
#[must_use]
pub fn selection_identity<S: TabShell>(
    tab: &Tab<S>,
    active_tab_id: u64,
    pick: Option<ChartPick<'_>>,
) -> SelectionIdentity {
    let focused_side = tab.focused_side();
    let drawing_pane = tab.pane(tab.drawing_side());
    SelectionIdentity {
        active_tab_id,
        focused_pane_id: tab.pane(focused_side).id,
        focused_pane_side: focused_side,
        drawing: drawing_pane
            .drawings
            .selected()
            .and_then(|index| drawing_pane.drawings.items().get(index))
            .map(|drawing| (drawing_pane.id, drawing.id.0)),
        paper_trade_row: match pick {
            Some(ChartPick::Session(row)) => Some(row),
            _ => None,
        },
        journaled_trade: crate::interaction::journaled_trade_selection(pick),
    }
}

/// Owned projection of the active tab's current selection.
#[must_use]
pub fn selection_snapshot<S: TabShell>(
    tab: &Tab<S>,
    active_tab_id: u64,
    pick: Option<ChartPick<'_>>,
) -> SelectionSnapshot {
    let focused_side = tab.focused_side();
    let focused_pane = tab.pane(focused_side);
    let drawing_side = tab.drawing_side();
    let drawing_pane = tab.pane(drawing_side);
    let drawing = drawing_pane
        .drawings
        .selected()
        .and_then(|index| {
            drawing_pane
                .drawings
                .items()
                .get(index)
                .map(|drawing| (index, drawing))
        })
        .map(|(index, drawing)| {
            drawing_selection(drawing_pane.id, pane_side_dto(drawing_side), index, drawing)
        });
    SelectionSnapshot {
        active_tab_id: WireU64::new(active_tab_id),
        focused_pane_id: WireU64::new(focused_pane.id),
        focused_pane_side: pane_side_dto(focused_side),
        drawing,
        paper_trade_row: crate::interaction::session_trade_selection(pick),
        journaled_trade: crate::interaction::journaled_trade_selection(pick),
        event_row: unavailable("event_stream_selection_is_not_available"),
    }
}
