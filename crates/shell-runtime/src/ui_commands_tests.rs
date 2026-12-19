#![allow(clippy::unreachable)]

use std::path::PathBuf;

use crate::paper_account::PaperAccount as HostAccount;
use quantick_alerts::AlertError;
use quantick_chart::state::SpecSelector;
use quantick_chart_interaction::pane::PaneSide;
use quantick_control::{envelope::ActorKind, error::ControlError, wire::WireU64};
use quantick_control_handlers::{
    OpenTabs, TabDirectory,
    alerts::{AlertDefinitionsPort, AlertsHost},
    canvas::{CanvasHost, owner::CanvasOwner},
    deal_recorder::{DealRecorder, DealRecordingPort},
    desk::{DeskHost, DeskOwner},
    layout::{CanvasReading, LayoutHost, LayoutOwner, LayoutTab},
    market_palette::{MarketPaletteHost, MarketPaletteOwner, MarketTabs, TabOpening},
    market_tab::{FeedSelection, LentTab, MarketTab, MarketTabHost, RecoveredFeed, SourceOutcome},
    notify::{Attention, AttentionHost},
    orderflow_settings::{OrderflowSettingsHost, OrderflowSettingsOwner, PanelSeat},
    owner_fault::OwnerFault,
    session::{ReplayReading, SessionTab},
    settings::{SettingsOwner, SettleError},
    strategy_describe::StrategyDescribeHost,
    trade::{PaperHost, PaperOwner, TradeDesk},
    widgets::WidgetError,
    window_act::{WindowHost, WindowOwner},
    workspace_book::WorkspaceBookHost,
};
use quantick_control_wire::market_palette::MarketPaletteOpenInput;
use quantick_control_wire::notify::AgentPopup;
use quantick_control_wire::settings_sections::{
    DeskAct, SettingsAct, SettingsReadings, SettingsSection,
};
use quantick_control_wire::strategy_describe::{
    Command as DescribeCommand, Phase as DescribePhase, Status as DescribeStatus,
};
use quantick_control_wire::workspace::LayoutPickerResult;
use quantick_engine::bar_registry::BarConfiguration;
use quantick_engine::civil::TzOffset;
use quantick_paper::{
    PaperAccount,
    report::session_edit::{JournalEdit, JournalEditOutcome, JournalScope, SessionEditError},
};
use quantick_session::paper::{SharedChange, TabPaper, TradeCommand};
use quantick_session::strategy_desk::{Asset, StrategyDeskCommand};
use quantick_session::tab::test_support::test_config;
use quantick_session::window_act::WindowAct;
use quantick_session::workspace_menu::WorkspaceCommand;
use quantick_session::{HistoryAct, HistoryOutcome, SessionSnapshot};
use quantick_sources::history_reach::HistoryReach;
use quantick_sources::history_run::Press;
use quantick_sources::recovery::{AutoRoll, Recovery};
use quantick_stores::{
    alerts::AlertRuntime,
    config::AppConfig,
    market_list::{MarketSnapshot, OpenChoice, SwitchTarget},
    symbol_catalog::SymbolCatalog,
    symbols_file::AddedSymbols,
    ui_state::{AssetFolds, OrderFlowPanel, PanelSection},
};
use quantick_ui_model::command::{UiCommand, UiCommandPort};
use quantick_workspace::{
    canvas::{
        CanvasCommand, CanvasRect, CanvasRefusal, CanvasState, Drawn, LAYOUT_PRESETS, LayoutPreset,
        preset,
    },
    layout_document::{LayoutBook, LayoutError, LayoutId},
};

use super::{CommandExecutor, execute};
use crate::workspace_owners::WorkspaceHand;

struct FakeHost {
    config: AppConfig,
    added: AddedSymbols,
    symbols_path: PathBuf,
    acts: Vec<WindowAct>,
    act_result: bool,
    palette_present: bool,
    palette_shown: Vec<(String, Option<SwitchTarget>)>,
    canvas_state: Option<CanvasState>,
    toasts: Vec<String>,
    alerts_open: Result<(), AlertError>,
    alerts_opened: usize,
    alert_runtime: AlertRuntime,
    layout_book: LayoutBook,
    preset_picked: Vec<&'static str>,
    preset_changed: bool,
    context_moves: Vec<(u64, usize, usize)>,
    desk_present: bool,
    desk_acts: Vec<DeskAct>,
    desk_result: bool,
    settings_settled: Vec<SettingsAct>,
    settings_refusal: Option<SettleError>,
    trade_desk: Option<FakeTradeDesk>,
    panel: OrderFlowPanel,
    folds: AssetFolds,
    panel_flow_shown: bool,
    describe_commands: Vec<DescribeCommand>,
    describe_refusal: Option<ControlError>,
    rows: Vec<WorkspaceCommand>,
    history_tab: Option<PressTab>,
    history_default: HistoryReach,
}

impl Default for FakeHost {
    fn default() -> Self {
        Self {
            config: test_config(),
            added: AddedSymbols::default(),
            symbols_path: PathBuf::new(),
            acts: Vec::new(),
            act_result: false,
            palette_present: false,
            palette_shown: Vec::new(),
            canvas_state: None,
            toasts: Vec::new(),
            alerts_open: Ok(()),
            alerts_opened: 0,
            alert_runtime: AlertRuntime::open(PathBuf::new(), 0),
            layout_book: LayoutBook::default(),
            preset_picked: Vec::new(),
            preset_changed: true,
            context_moves: Vec::new(),
            desk_present: true,
            desk_acts: Vec::new(),
            desk_result: true,
            settings_settled: Vec::new(),
            settings_refusal: None,
            trade_desk: None,
            panel: OrderFlowPanel::default(),
            folds: AssetFolds::default(),
            panel_flow_shown: true,
            describe_commands: Vec::new(),
            describe_refusal: None,
            rows: Vec::new(),
            history_tab: None,
            history_default: HistoryReach::Sessions(1),
        }
    }
}

/// A desk on the host's own account, whose report answers through it.
struct FakeTradeDesk(TabPaper<HostAccount>);

impl FakeTradeDesk {
    fn new() -> Self {
        let core = PaperAccount::with_trades_dir(PathBuf::new());
        Self(TabPaper::new(HostAccount::new(core)))
    }
}

impl std::ops::Deref for FakeTradeDesk {
    type Target = TabPaper<HostAccount>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for FakeTradeDesk {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl WindowOwner for FakeHost {
    fn act(&mut self, act: WindowAct) -> bool {
        self.acts.push(act);
        self.act_result
    }
}

impl WindowHost for FakeHost {
    fn surfaces(&mut self) -> Box<dyn WindowOwner + '_> {
        Box::new(self)
    }
}

impl WindowOwner for &mut FakeHost {
    fn act(&mut self, act: WindowAct) -> bool {
        (**self).act(act)
    }
}

impl AlertDefinitionsPort for FakeHost {
    fn alert_open(&mut self) -> Result<(), AlertError> {
        self.alerts_opened += 1;
        self.alerts_open.clone()
    }
    fn alert_runtime(&mut self) -> &mut AlertRuntime {
        &mut self.alert_runtime
    }
}

impl AlertsHost for FakeHost {
    fn alerts(&mut self) -> Box<dyn AlertDefinitionsPort + '_> {
        Box::new(self)
    }
}

struct FakeLayoutTab<'a> {
    picked: &'a mut Vec<&'static str>,
    changed: bool,
}

impl LayoutTab for FakeLayoutTab<'_> {
    fn reading(&self) -> CanvasReading {
        panic!("unused in ui_commands_tests")
    }
    fn has_pane(&self, _: usize) -> bool {
        false
    }
    fn focused_side(&self) -> PaneSide {
        PaneSide::Flow
    }
    fn last_canvas_width(&self) -> f32 {
        0.0
    }
    fn pick_preset(&mut self, preset: &'static LayoutPreset) -> bool {
        self.picked.push(preset.id);
        self.changed
    }
    fn set_split_fraction(&mut self, _: f32) -> bool {
        false
    }
    fn set_context_collapsed(&mut self, _: bool) -> bool {
        false
    }
    fn flow_has_rail(&self) -> bool {
        false
    }
    fn set_flow_collapsed(&mut self, _: bool) -> bool {
        false
    }
    fn shows(&self, _: PaneSide) -> bool {
        false
    }
    fn focus(&mut self, _: PaneSide) -> bool {
        false
    }
    fn bars_mut(&mut self, _: usize) -> Option<&mut SpecSelector> {
        None
    }
    fn set_pane_bar_spec(&mut self, _: usize, _: BarConfiguration) -> Result<bool, OwnerFault> {
        Ok(false)
    }
    fn resize_context_pair(
        &mut self,
        _: u64,
        _: (u64, u64),
        _: f32,
        _: ActorKind,
    ) -> Option<Result<(f32, bool), OwnerFault>> {
        None
    }
}

struct FakeLayoutOwner<'a> {
    layout_book: &'a LayoutBook,
    context_moves: &'a mut Vec<(u64, usize, usize)>,
    tab: FakeLayoutTab<'a>,
}

impl TabDirectory for FakeLayoutOwner<'_> {
    fn active_tab_index(&self) -> usize {
        0
    }
    fn tab_position(&self, _: u64) -> Option<usize> {
        None
    }
    fn tab_id_at(&self, _: usize) -> u64 {
        1
    }
}

impl LayoutOwner for FakeLayoutOwner<'_> {
    fn layout_book(&self) -> &LayoutBook {
        self.layout_book
    }
    fn focused_pane_layout(&self) -> LayoutId {
        LayoutId(1)
    }
    fn shown_count(&self, _: LayoutId) -> usize {
        0
    }
    fn switch_pane_layout(
        &mut self,
        _: u64,
        _: PaneSide,
        _: LayoutId,
    ) -> Result<bool, LayoutError> {
        Ok(false)
    }
    fn create_layout(&mut self, _: Option<&str>) -> Result<LayoutId, LayoutError> {
        Ok(LayoutId(1))
    }
    fn rename_layout(&mut self, _: LayoutId, _: &str) -> Result<bool, LayoutError> {
        Ok(false)
    }
    fn move_context_pane(&mut self, tab_id: u64, from: usize, to: usize) -> bool {
        self.context_moves.push((tab_id, from, to));
        true
    }
    fn layout_tab(&mut self, _: usize) -> Option<&mut dyn LayoutTab> {
        Some(&mut self.tab)
    }
}

impl LayoutHost for FakeHost {
    fn layout(&mut self) -> Box<dyn LayoutOwner + '_> {
        Box::new(FakeLayoutOwner {
            layout_book: &self.layout_book,
            context_moves: &mut self.context_moves,
            tab: FakeLayoutTab {
                picked: &mut self.preset_picked,
                changed: self.preset_changed,
            },
        })
    }
}

struct FakeDesk<'a>(&'a mut FakeHost);

impl SettingsOwner for FakeDesk<'_> {
    fn readings(&self) -> SettingsReadings {
        SettingsReadings::default()
    }
    fn settle(&mut self, act: SettingsAct) -> Result<(), SettleError> {
        if let Some(error) = self.0.settings_refusal.clone() {
            return Err(error);
        }
        self.0.settings_settled.push(act);
        Ok(())
    }
}

impl DealRecordingPort for FakeDesk<'_> {
    fn deal_recorder(&mut self, _: usize) -> Option<&mut dyn DealRecorder> {
        None
    }
}

impl DeskOwner for FakeDesk<'_> {
    fn act(&mut self, act: DeskAct) -> bool {
        self.0.desk_acts.push(act);
        self.0.desk_result
    }
}

impl DeskHost for FakeHost {
    fn desk(&mut self) -> Option<Box<dyn DeskOwner + '_>> {
        self.desk_present
            .then(|| Box::new(FakeDesk(self)) as Box<dyn DeskOwner + '_>)
    }
}

struct FakePaper<'a>(&'a mut FakeHost);

impl PaperOwner for FakePaper<'_> {
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        self.0
            .trade_desk
            .as_ref()
            .map(|desk| desk as &dyn TradeDesk)
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        self.0
            .trade_desk
            .as_mut()
            .map(|desk| desk as &mut dyn TradeDesk)
    }
    fn persist(&mut self, _: SharedChange) {}
    fn journal_scope(&self) -> JournalScope {
        JournalScope {
            dir: PathBuf::new(),
            live: Vec::new(),
        }
    }
    fn journal_timezone(&self) -> TzOffset {
        TzOffset::default()
    }
    fn edit_journal(&mut self, _: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        panic!("unused in ui_commands_tests")
    }
}

impl PaperHost for FakeHost {
    fn paper(&mut self) -> Box<dyn PaperOwner + '_> {
        Box::new(FakePaper(self))
    }
}

struct FakePanelOwner<'a>(&'a mut FakeHost);

impl OrderflowSettingsOwner for FakePanelOwner<'_> {
    fn panel_seat(&mut self, _: u64) -> Result<PanelSeat<'_>, ControlError> {
        Ok(PanelSeat {
            panel: &mut self.0.panel,
            folds: &mut self.0.folds,
            asset: "BTCUSDT",
            flow_shown: self.0.panel_flow_shown,
            lights_offered: false,
        })
    }
}

impl OrderflowSettingsHost for FakeHost {
    fn panel_owner(&mut self) -> Box<dyn OrderflowSettingsOwner + '_> {
        Box::new(FakePanelOwner(self))
    }
}

impl StrategyDescribeHost for FakeHost {
    fn describe(&mut self, command: DescribeCommand) -> Result<DescribeStatus, ControlError> {
        if let Some(error) = self.describe_refusal.clone() {
            return Err(error);
        }
        self.describe_commands.push(command);
        Ok(DescribeStatus {
            revision: WireU64(0),
            phase: DescribePhase::Closed,
            message: String::new(),
            transcript: Vec::new(),
            summary: None,
            source: None,
            markers: Vec::new(),
            saved_id: None,
        })
    }
}

struct NoTabs;
impl MarketTabs for NoTabs {
    fn focus_tab(&mut self, _: usize) {}
    fn open_tab(&mut self, _: &OpenChoice, _: Option<BarConfiguration>) -> TabOpening {
        Err(OwnerFault::new("unused"))
    }
    fn set_flow_bar(&mut self, _: u64, _: BarConfiguration) -> Result<(), OwnerFault> {
        Err(OwnerFault::new("unused"))
    }
}

struct FakePalette<'a>(&'a mut FakeHost);

impl MarketPaletteOwner for FakePalette<'_> {
    fn listed_markets(&self) -> MarketSnapshot {
        MarketSnapshot::default()
    }
    fn market_tabs(&mut self) -> Box<dyn MarketTabs + '_> {
        Box::new(NoTabs)
    }
    fn market_catalog(&mut self) -> SymbolCatalog<'_> {
        SymbolCatalog {
            config: &mut self.0.config,
            added: &mut self.0.added,
            path: &self.0.symbols_path,
        }
    }
    fn show_market_palette(&mut self, query: &str, target: Option<SwitchTarget>) {
        self.0.palette_shown.push((query.to_owned(), target));
    }
}

impl MarketPaletteHost for FakeHost {
    fn market_palette(&mut self) -> Option<Box<dyn MarketPaletteOwner + '_>> {
        self.palette_present
            .then(|| Box::new(FakePalette(self)) as Box<dyn MarketPaletteOwner + '_>)
    }
}

enum NoMarketTab {}

impl MarketTab for NoMarketTab {
    fn market(&self) -> FeedSelection {
        match *self {}
    }
    fn switch_market(&mut self, _: &AppConfig, _: &str, _: &str) -> SourceOutcome {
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

impl TabDirectory for FakeHost {
    fn active_tab_index(&self) -> usize {
        0
    }
    fn tab_position(&self, _: u64) -> Option<usize> {
        None
    }
    fn tab_id_at(&self, _: usize) -> u64 {
        1
    }
}

impl OpenTabs for FakeHost {
    type Tab = NoMarketTab;
    type Workspace = Self;
    fn tab_count(&self) -> usize {
        0
    }
    fn open_tab(&self, _: usize) -> Option<&Self::Tab> {
        None
    }
    fn config(&self) -> &AppConfig {
        &self.config
    }
    fn rail_magnet(&self) -> bool {
        false
    }
    fn workspace_reads(&self) -> &Self::Workspace {
        self
    }
}

impl MarketTabHost for FakeHost {
    fn market_tab_mut(&mut self, _: usize) -> Option<LentTab<'_>> {
        Some(LentTab {
            tab: self.history_tab.as_mut()?,
            config: &self.config,
            history_default: &mut self.history_default,
        })
    }
    fn drawing_gesture_on(&self, _: &str, _: &str, _: &str) -> bool {
        false
    }
    fn carry_market_drawings(&mut self, _: &str, _: &str, _: &str) -> usize {
        0
    }
}

impl SessionTab for NoMarketTab {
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

struct FakeCanvas<'a>(&'a mut CanvasState);

impl CanvasOwner for FakeCanvas<'_> {
    fn state(&self) -> &CanvasState {
        self.0
    }
    fn drawn(&self) -> Drawn {
        Drawn {
            area: CanvasRect::new(0.0, 0.0, 800.0, 600.0),
            columns: false,
        }
    }
    fn saved(&self) -> Option<CanvasState> {
        None
    }
    fn unsaved(&self) -> bool {
        false
    }
    fn origin(&self) -> (f32, f32) {
        (0.0, 0.0)
    }
    fn monitor(&self, _: CanvasRect) -> Option<String> {
        None
    }
    fn pick_layout(&mut self, preset: &'static LayoutPreset) {
        *self.0 = CanvasState::from_preset(preset);
    }
    fn show_widget(&mut self, _: &'static str) -> Result<(), WidgetError> {
        Ok(())
    }
    fn act(
        &mut self,
        saved: Option<&CanvasState>,
        command: CanvasCommand,
    ) -> Result<(bool, Option<u32>), CanvasRefusal> {
        self.0.execute(saved, self.drawn(), command)
    }
    fn open_window_menu(&mut self) -> bool {
        false
    }
    fn picker_read(&self) -> LayoutPickerResult {
        panic!("UiCommand::Canvas does not read the picker")
    }
}

impl CanvasHost for FakeHost {
    fn canvas_owner(&mut self) -> Option<Box<dyn CanvasOwner + '_>> {
        self.canvas_state
            .as_mut()
            .map(|state| Box::new(FakeCanvas(state)) as Box<dyn CanvasOwner + '_>)
    }
}

struct FakeAttention<'a>(&'a mut Vec<String>);

impl Attention for FakeAttention<'_> {
    fn show_popup(&mut self, _: AgentPopup) {}
    fn show_toast(&mut self, message: String) {
        self.0.push(message);
    }
    fn sound_alert(&mut self) -> Option<String> {
        None
    }
}

impl AttentionHost for FakeHost {
    fn attention(&mut self) -> Box<dyn Attention + '_> {
        Box::new(FakeAttention(&mut self.toasts))
    }
}

impl WorkspaceBookHost for FakeHost {}

impl WorkspaceHand for FakeHost {
    fn workspace_row(&mut self, command: WorkspaceCommand) {
        self.rows.push(command);
    }
}

#[test]
fn workspace_command_runs_the_row_by_hand() {
    let mut host = FakeHost::default();
    let set = WorkspaceCommand::Set("Default".to_owned());
    assert!(execute(&mut host, UiCommand::Workspace(set.clone())).expect("row runs"));
    assert_eq!(host.rows, vec![set]);
}

/// A tab that answers History acts and nothing else.
#[derive(Default)]
struct PressTab(Vec<HistoryAct>);

impl MarketTab for PressTab {
    fn market(&self) -> FeedSelection {
        unreachable!("history reads no market")
    }
    fn switch_market(&mut self, _: &AppConfig, _: &str, _: &str) -> SourceOutcome {
        unreachable!("history switches no market")
    }
    fn paper_open(&self) -> bool {
        false
    }
    fn unlisted(&self) -> Option<String> {
        None
    }
    fn roll_memory(&mut self) -> &mut AutoRoll {
        unreachable!("history rolls nothing")
    }
    fn recover(&mut self, _: &AppConfig, _: Recovery) -> RecoveredFeed {
        unreachable!("history recovers no feed")
    }
    fn pages_history(&self, _: &AppConfig) -> bool {
        true
    }
    fn history(&mut self, _: &AppConfig, act: HistoryAct) -> HistoryOutcome {
        self.0.push(act);
        HistoryOutcome::Pressed(Press::Start)
    }
    fn session(&self) -> SessionSnapshot {
        unreachable!("the press reads no session")
    }
}

#[test]
fn history_press_runs_on_the_active_tab_and_moves_the_window_default() {
    let reach = HistoryReach::Hours(4);
    let press = HistoryAct::Press(reach);
    let mut host = FakeHost {
        history_tab: Some(PressTab::default()),
        ..Default::default()
    };
    assert!(execute(&mut host, UiCommand::History(press)).expect("press runs"));
    assert_eq!(host.history_tab.expect("tab").0, vec![press]);
    assert_eq!(host.history_default, reach);
}

#[test]
fn history_press_without_a_tab_to_lend_changes_nothing() {
    let mut host = FakeHost::default();
    let press = UiCommand::History(HistoryAct::Press(HistoryReach::Hours(1)));
    assert!(!execute(&mut host, press).expect("no tab is no refusal"));
}

#[test]
fn window_command_forwards_act_and_returns_changed_flag() {
    let mut host = FakeHost {
        act_result: true,
        ..Default::default()
    };
    let changed = CommandExecutor(&mut host)
        .send(UiCommand::Window(WindowAct::ToggleDock))
        .expect("window act succeeds");
    assert!(changed);
    assert_eq!(host.acts, vec![WindowAct::ToggleDock]);
}

#[test]
fn show_market_palette_forwards_query_when_available() {
    let mut host = FakeHost {
        palette_present: true,
        ..Default::default()
    };
    let changed = execute(
        &mut host,
        UiCommand::ShowMarketPalette(MarketPaletteOpenInput {
            query: "BTC".to_owned(),
            switch: false,
        }),
    )
    .expect("palette opens");
    assert!(changed);
    assert_eq!(host.palette_shown, vec![("BTC".to_owned(), None)]);
}

#[test]
fn show_market_palette_refuses_when_host_has_no_palette() {
    let mut host = FakeHost::default();
    let error = execute(
        &mut host,
        UiCommand::ShowMarketPalette(MarketPaletteOpenInput::default()),
    )
    .expect_err("missing palette must be refused");
    assert!(!error.message.is_empty());
}

#[test]
fn switch_market_refuses_when_active_tab_has_no_market() {
    let mut host = FakeHost {
        palette_present: true,
        ..Default::default()
    };
    let error = execute(&mut host, UiCommand::switch_market())
        .expect_err("switch mode without a listed live tab must be refused");
    assert!(!error.message.is_empty());
}

#[test]
fn canvas_command_applies_to_active_canvas_and_refuses_when_unavailable() {
    let mut missing = FakeHost::default();
    let error = execute(
        &mut missing,
        UiCommand::Canvas(CanvasCommand::Float {
            slot: 0,
            rect: None,
        }),
    )
    .expect_err("missing canvas must be refused");
    assert!(!error.message.is_empty());

    let mut host = FakeHost {
        canvas_state: Some(CanvasState::from_preset(preset("time+flow").unwrap())),
        ..Default::default()
    };
    let changed = execute(
        &mut host,
        UiCommand::Canvas(CanvasCommand::Float {
            slot: 0,
            rect: None,
        }),
    )
    .expect("float command succeeds");
    assert!(changed);
}

#[test]
fn open_alerts_opens_window_and_maps_unavailable() {
    let mut host = FakeHost::default();
    assert!(execute(&mut host, UiCommand::OpenAlerts).expect("alerts opens"));
    assert_eq!(host.alerts_opened, 1);

    host.alerts_open = Err(AlertError::Unavailable);
    let error = execute(&mut host, UiCommand::OpenAlerts).expect_err("unavailable refused");
    assert!(!error.message.is_empty());
}

#[test]
fn show_toast_forwards_message_to_attention_host() {
    let mut host = FakeHost::default();
    assert!(execute(&mut host, UiCommand::ShowToast("alert failed".to_owned())).unwrap());
    assert_eq!(host.toasts, vec!["alert failed".to_owned()]);
}

#[test]
fn strategy_desk_command_runs_through_hand_dispatch() {
    let mut host = FakeHost::default();
    let sent = (
        1,
        StrategyDeskCommand::PauseAsset(Asset {
            symbol: "BTCUSDT".to_owned(),
            bar_type: "1m".to_owned(),
        }),
    );
    assert!(execute(&mut host, UiCommand::StrategyDesk(sent)).unwrap());
}

#[test]
fn apply_layout_preset_picks_known_preset_and_refuses_unknown_id() {
    let mut host = FakeHost::default();
    let id = LAYOUT_PRESETS[0].id;
    let changed =
        execute(&mut host, UiCommand::ApplyLayoutPreset(id)).expect("known preset applies");
    assert!(changed);
    assert_eq!(host.preset_picked, vec![id]);

    let error = execute(&mut host, UiCommand::ApplyLayoutPreset("no_such_preset"))
        .expect_err("unknown preset refused");
    assert!(error.message.contains("no_such_preset"));
}

#[test]
fn move_context_chart_forwards_active_tab_and_indices() {
    let mut host = FakeHost::default();
    let changed = execute(&mut host, UiCommand::MoveContextChart { from: 1, to: 0 })
        .expect("move context chart succeeds");
    assert!(changed);
    assert_eq!(host.context_moves, vec![(1, 1, 0)]);
}

#[test]
fn desk_command_forwards_act_and_refuses_when_desk_unavailable() {
    let mut host = FakeHost::default();
    let act = DeskAct::OpenSettings(SettingsSection::Display);
    assert!(execute(&mut host, UiCommand::Desk(act)).expect("desk act succeeds"));
    assert_eq!(host.desk_acts, vec![act]);

    host.desk_present = false;
    let error = execute(&mut host, UiCommand::Desk(DeskAct::Save("menu")))
        .expect_err("missing desk refused");
    assert!(!error.message.is_empty());
}

#[test]
fn trade_command_forwards_to_active_desk_and_noops_without_desk() {
    let mut host = FakeHost::default();
    assert!(!execute(&mut host, UiCommand::Trade(TradeCommand::Flatten)).expect("no desk ok"));

    host.trade_desk = Some(FakeTradeDesk::new());
    assert!(
        !execute(&mut host, UiCommand::Trade(TradeCommand::CancelAll))
            .expect("empty cancel executes")
    );
}

#[test]
fn open_orderflow_panel_opens_section_and_refuses_when_flow_hidden() {
    let mut host = FakeHost::default();
    let changed =
        execute(&mut host, UiCommand::OpenOrderFlowPanel(PanelSection::L2)).expect("panel opens");
    assert!(changed);
    assert!(host.panel.is_open());

    host.panel_flow_shown = false;
    let error = execute(&mut host, UiCommand::OpenOrderFlowPanel(PanelSection::L2))
        .expect_err("hidden flow pane refused");
    assert!(!error.message.is_empty());
}

#[test]
fn describe_strategy_forwards_command_and_propagates_refusal() {
    let mut host = FakeHost::default();
    assert!(
        execute(
            &mut host,
            UiCommand::DescribeStrategy(DescribeCommand::Open),
        )
        .expect("describe opens")
    );
    assert_eq!(host.describe_commands, vec![DescribeCommand::Open]);

    host.describe_refusal = Some(ControlError::invalid_request("provider unavailable"));
    let error = execute(
        &mut host,
        UiCommand::DescribeStrategy(DescribeCommand::Open),
    )
    .expect_err("refusal propagates");
    assert_eq!(error.message, "provider unavailable");
}

#[test]
fn settings_command_settles_row_and_propagates_theme_refusal() {
    let mut host = FakeHost::default();
    let act = SettingsAct::PerfReadings(true);
    assert!(execute(&mut host, UiCommand::Settings(act)).expect("settings settles"));
    assert_eq!(host.settings_settled, vec![act]);

    host.settings_refusal = Some(SettleError::Theme("disk full".to_owned()));
    let error = execute(
        &mut host,
        UiCommand::Settings(SettingsAct::PerfReadings(false)),
    )
    .expect_err("theme error propagates");
    assert_eq!(error.message, "disk full");
}
