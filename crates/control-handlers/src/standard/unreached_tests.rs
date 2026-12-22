//! A standard host no code ever reaches: an empty enum that names every port
//! the standard families dock against, so the contract's descriptors and
//! schemas build headless. Every method is the empty match; none can run.

use quantick_chart::loading::LoadingTracker;
use quantick_chart_interaction::drawing_model::DrawingId;
use quantick_control::system::{BuildIdentity, BuiltBy};
use quantick_control::{error::ControlError, wire::WireU64};
use quantick_control_host::journal::NewEvent;
use quantick_drawings::{DrawingTool, Drawings, PresetHost};
use quantick_engine::bar_registry::BarConfiguration;
use quantick_session::strategy_reading::ArmedReading;
use quantick_session::{HistoryAct, HistoryOutcome, SessionSnapshot};
use quantick_sources::recovery::{AutoRoll, Recovery};
use quantick_sources::sync::Desync;
use quantick_sources::timing::FeedLatency;
use quantick_stores::appearance::AppearanceStore;
use quantick_stores::config::AppConfig;

use crate::analysis::{AnalysisPaneEntry, AnalysisTab};
use crate::bubble_pane::{AssetSave, BubbleLook, BubblePane, BubbleTheme, TickSpherePane};
use crate::bubble_scale::{BubbleScalePane, BubbleScalePort};
use crate::chart::{ChartPort, ChartTab, ChartTabPane};
use crate::feed_source::{FeedLens, FeedSnapshot};
use crate::health::{FrameReading, HealthScopePort, HealthTab, PaneHealthRead};
use crate::interaction::InteractionLens;
use crate::market_tab::{
    DrawingGestures, FeedSelection, LentTab, MarketTab, MarketTabOwner, RecoveredFeed,
};
use crate::orderflow::{OrderflowPaneEntry, OrderflowPort, PanelVisit};
use crate::scene::SceneLens;
use crate::session::{ReplayReading, SessionTab};
use crate::trade::TradeDesk;
use crate::workspace::{
    WorkspacePaneRead, WorkspaceScopePort, WorkspaceScopeTab, WorkspaceTabReading,
    WorkspaceWindowReading,
};
use crate::{JournalAccess, OpenTabs, TabDirectory};
use quantick_control_wire::bubble_scale::BubbleScaleTarget;
use quantick_control_wire::chart::ViewportSnapshot;
use quantick_control_wire::health::{DrainTimeSnapshot, FeedIntegritySnapshot};
use quantick_control_wire::interaction::{CursorSnapshot, SelectionSnapshot};
use quantick_control_wire::opening_scale::OpeningScaleTarget;
use quantick_control_wire::scene::SceneSnapshot;

/// The host, its tab, pane, workspace, lent calls, access and lens at once.
pub(crate) enum Unreached {}

impl BuiltBy for Unreached {
    const BUILD: BuildIdentity = BuildIdentity {
        application_version: "unreached",
        git_commit: None,
    };
}

impl SceneLens<Unreached> for Unreached {
    fn scene(host: &Unreached) -> SceneSnapshot {
        match *host {}
    }
}

impl FeedLens<Unreached> for Unreached {
    fn feed(host: &Unreached, _: Option<i64>) -> FeedSnapshot {
        match *host {}
    }
}

impl InteractionLens<Unreached> for Unreached {
    fn cursor(host: &Unreached) -> CursorSnapshot {
        match *host {}
    }
    fn selection(host: &Unreached) -> SelectionSnapshot {
        match *host {}
    }
}

impl JournalAccess for Unreached {
    fn record_event(&mut self, _: NewEvent) -> WireU64 {
        match *self {}
    }
    fn now_unix_ms(&self) -> i64 {
        match *self {}
    }
    fn recorded_actor(&self) -> Option<(quantick_control::envelope::ActorKind, &str)> {
        match *self {}
    }
}

impl crate::notify::NotifyAccess for Unreached {
    fn record_event(&mut self, _: NewEvent) {
        match *self {}
    }
}

impl crate::lend::WorkspaceLender for Unreached {
    type Calls<'a> = Unreached;
    fn calls(&mut self) -> Unreached {
        match *self {}
    }
}

/// Lent calls that never exist convert into every owner a host lends.
macro_rules! lends {
    ($($port:path),* $(,)?) => {$(
        impl<'a> From<Unreached> for Box<dyn $port + 'a> {
            fn from(never: Unreached) -> Self {
                match never {}
            }
        }
    )*};
}

lends!(
    crate::alerts::AlertDefinitionsPort,
    crate::annotate::AnnotateOwner,
    crate::appearance::AppearancePort,
    crate::chart_settings::ChartStyleOwner,
    quantick_control_wire::drawing_magnet::RailMagnetPort,
    crate::indicator_host::IndicatorOwner,
    crate::layout::LayoutOwner,
    crate::notify::Attention,
    crate::orderflow_settings::OrderflowSettingsOwner,
    crate::replay::ReplayTransportPort,
    crate::trade::PaperOwner,
    crate::window_act::WindowOwner,
);

impl<'a> From<Unreached> for Option<Box<dyn crate::workspace_book::WorkspaceOwner + 'a>> {
    fn from(never: Unreached) -> Self {
        match never {}
    }
}

impl<'a> From<Unreached> for Option<Box<dyn crate::canvas::owner::CanvasOwner + 'a>> {
    fn from(never: Unreached) -> Self {
        match never {}
    }
}

impl<'a> From<Unreached> for Option<Box<dyn crate::desk::DeskOwner + 'a>> {
    fn from(never: Unreached) -> Self {
        match never {}
    }
}

impl<'a> From<Unreached> for Option<Box<dyn crate::market_palette::MarketPaletteOwner + 'a>> {
    fn from(never: Unreached) -> Self {
        match never {}
    }
}

impl<'a> From<Unreached> for Option<Box<dyn crate::widgets::WidgetOwner + 'a>> {
    fn from(never: Unreached) -> Self {
        match never {}
    }
}

impl<'a> From<Unreached> for Option<crate::home_tab::HomeTab<'a>> {
    fn from(never: Unreached) -> Self {
        match never {}
    }
}

impl From<Unreached> for &mut dyn PresetHost {
    fn from(never: Unreached) -> Self {
        match never {}
    }
}

impl crate::strategy_describe::DescribeOwner for Unreached {
    fn describe(
        &mut self,
        _: quantick_control_wire::strategy_describe::Command,
    ) -> Result<quantick_control_wire::strategy_describe::Status, ControlError> {
        match *self {}
    }
}

impl<'a> MarketTabOwner<'a> for Unreached {
    fn lend_tab(self, _: usize) -> Option<LentTab<'a>> {
        match self {}
    }
    fn carry_market_drawings(&mut self, _: &str, _: &str, _: &str) -> usize {
        match *self {}
    }
}

impl TabDirectory for Unreached {
    fn active_tab_index(&self) -> usize {
        match *self {}
    }
    fn tab_position(&self, _: u64) -> Option<usize> {
        match *self {}
    }
    fn tab_id_at(&self, _: usize) -> u64 {
        match *self {}
    }
}

impl OpenTabs for Unreached {
    type Tab = Unreached;
    type Workspace = Unreached;
    fn tab_count(&self) -> usize {
        match *self {}
    }
    fn open_tab(&self, _: usize) -> Option<&Unreached> {
        match *self {}
    }
    fn config(&self) -> &AppConfig {
        match *self {}
    }
    fn rail_magnet(&self) -> bool {
        match *self {}
    }
    fn workspace_reads(&self) -> &Unreached {
        match *self {}
    }
}

impl crate::addressed_pane::AddressedPanePort for Unreached {
    type Pane = Unreached;
    fn addressed_pane(&mut self, _: WireU64, _: WireU64) -> Result<&mut Unreached, ControlError> {
        match *self {}
    }
}

impl HealthScopePort for Unreached {
    const HIGH_LAG_MS: i64 = 0;
    fn frame(&self) -> FrameReading {
        match *self {}
    }
}

impl WorkspaceScopePort for Unreached {
    fn workspace_window(&self) -> WorkspaceWindowReading<'_> {
        match *self {}
    }
    fn pane_layout_id(&self, _: u64, _: usize) -> u64 {
        match *self {}
    }
}

impl crate::market_windows::NativeWindowHost for Unreached {}

impl AnalysisTab for Unreached {
    fn analysis_panes(&self) -> Vec<AnalysisPaneEntry<'_>> {
        match *self {}
    }
}

impl crate::chart_context::ArmedTab for Unreached {
    fn armed_on(&self, _: u64) -> Vec<ArmedReading<DrawingId>> {
        match *self {}
    }
}

impl ChartTab for Unreached {
    fn chart_market(&self) -> (&str, &str) {
        match *self {}
    }
    fn market_clock_ms(&self) -> Option<i64> {
        match *self {}
    }
    fn visit_chart_panes(&self, _: &AppConfig, _: &mut dyn FnMut(ChartTabPane<'_>)) {
        match *self {}
    }
}

impl HealthTab for Unreached {
    fn feed_integrity(&self) -> FeedIntegritySnapshot {
        match *self {}
    }
    fn loading(&self) -> &LoadingTracker {
        match *self {}
    }
    fn arrival_latency_ms(&self) -> Option<i64> {
        match *self {}
    }
    fn latency_split(&self) -> Option<FeedLatency> {
        match *self {}
    }
    fn drain_time(&self) -> Option<DrainTimeSnapshot> {
        match *self {}
    }
    fn trade_gate(&self) -> Option<&Desync> {
        match *self {}
    }
    fn visit_panes(&self, _: &mut dyn FnMut(&mut dyn Iterator<Item = PaneHealthRead<'_>>)) {
        match *self {}
    }
}

impl crate::attention::MarkTab for Unreached {
    fn cursor_snapshot(&self, _: u64, _: &AppConfig) -> CursorSnapshot {
        match *self {}
    }
}

impl SessionTab for Unreached {
    fn symbol(&self) -> &str {
        match *self {}
    }
    fn desk(&self) -> &dyn TradeDesk {
        match *self {}
    }
    fn replay(&self) -> Option<ReplayReading<'_>> {
        match *self {}
    }
}

impl WorkspaceScopeTab for Unreached {
    fn workspace_reading(&self) -> WorkspaceTabReading<'_> {
        match *self {}
    }
    fn visit_panes(&self, _: &mut dyn FnMut(&mut dyn Iterator<Item = WorkspacePaneRead>)) {
        match *self {}
    }
    fn history_reach_running(&self) -> bool {
        match *self {}
    }
}

impl MarketTab for Unreached {
    fn market(&self) -> FeedSelection {
        match *self {}
    }
    fn switch_market(
        &mut self,
        _: &AppConfig,
        _: &str,
        _: &str,
    ) -> quantick_session::tab_core::source::SourceOutcome {
        match *self {}
    }
    fn paper_open(&self) -> bool {
        match *self {}
    }
    fn unlisted(&self) -> Option<String> {
        match *self {}
    }
    fn roll_memory(&mut self) -> &mut AutoRoll {
        match *self {}
    }
    fn recover(&mut self, _: &AppConfig, _: Recovery) -> RecoveredFeed {
        match *self {}
    }
    fn pages_history(&self, _: &AppConfig) -> bool {
        match *self {}
    }
    fn history(&mut self, _: &AppConfig, _: HistoryAct) -> HistoryOutcome {
        match *self {}
    }
    fn session(&self) -> SessionSnapshot {
        match *self {}
    }
}

impl crate::appearance::AppearanceRead for Unreached {
    fn appearance_store(&self) -> &AppearanceStore {
        match *self {}
    }
}

impl BubbleTheme<()> for Unreached {
    fn bubble_theme(&self) {
        match *self {}
    }
}

impl ChartPort for Unreached {
    fn price_tag_progress(&self, _: u64) -> bool {
        match *self {}
    }
    fn chart_style(&self) -> &quantick_chart::style::ChartStyle {
        match *self {}
    }
}

impl OrderflowPort for Unreached {
    fn visit_orderflow_tabs(&self, _: &mut dyn FnMut(u64, &[OrderflowPaneEntry<'_>])) {
        match *self {}
    }
    fn visit_orderflow_panels(&self, _: &mut PanelVisit<'_>) {
        match *self {}
    }
}

impl DrawingGestures for Unreached {
    fn drawing_gesture_on(&self, _: &str, _: &str, _: &str) -> bool {
        match *self {}
    }
}

impl crate::axis_pane::AxisPane for Unreached {
    fn frame_price_range(&mut self, _: f64, _: f64) {
        match *self {}
    }
    fn fit_prices(&mut self) {
        match *self {}
    }
    fn reset_time_strip(&mut self, _: bool) -> bool {
        match *self {}
    }
    fn show_live_overview(&mut self) -> bool {
        match *self {}
    }
    fn centre_live(&mut self, _: bool) -> bool {
        match *self {}
    }
    fn framing(&self) -> ViewportSnapshot {
        match *self {}
    }
    fn native_tape(&mut self) -> Option<&mut dyn crate::axis_pane::NativeTape> {
        match *self {}
    }
}

impl BubblePane for Unreached {
    type Theme = ();
    fn tick_sphere_pane(&self) -> TickSpherePane {
        match *self {}
    }
    fn bubble_look(&mut self) -> Option<&mut dyn BubbleLook<()>> {
        match *self {}
    }
    fn asset_save(&mut self) -> Option<&mut dyn AssetSave> {
        match *self {}
    }
}

impl BubbleScalePort for Unreached {
    fn bubble_scale_pane(&self) -> Result<BubbleScalePane, ControlError> {
        match *self {}
    }
    fn set_bubble_scale(
        &mut self,
        _: BubbleScaleTarget,
        _: f32,
    ) -> Result<(bool, f32), ControlError> {
        match *self {}
    }
}

impl crate::flow_door::FlowConfigPane for Unreached {
    fn flow_door(&mut self) -> Option<&mut dyn quantick_orderflow::ConfigDoor> {
        match *self {}
    }
}

impl crate::opening_scale::OpeningScalePort for Unreached {
    fn tick_flow_active(&self) -> Result<bool, ControlError> {
        match *self {}
    }
    fn set_opening_scale(&mut self, _: OpeningScaleTarget, _: bool) -> Result<bool, ControlError> {
        match *self {}
    }
}

impl crate::pane_marks::PaneMarks for Unreached {
    fn marks(&mut self) -> &mut Drawings<DrawingTool> {
        match *self {}
    }
    fn marks_bars(&self) -> BarConfiguration {
        match *self {}
    }
    fn restamp_mark(&mut self, _: usize) {
        match *self {}
    }
}
