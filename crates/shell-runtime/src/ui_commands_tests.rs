use std::path::PathBuf;

use quantick_control_handlers::{
    OpenTabs, TabDirectory,
    market_palette::{MarketPaletteHost, MarketPaletteOwner, MarketTabs, TabOpening},
    market_tab::{FeedSelection, LentTab, MarketTab, MarketTabHost, RecoveredFeed, SourceOutcome},
    owner_fault::OwnerFault,
    window_act::{WindowHost, WindowOwner},
    workspace_book::WorkspaceBookHost,
};
use quantick_control_wire::market_palette::MarketPaletteOpenInput;
use quantick_engine::bar_registry::BarConfiguration;
use quantick_session::tab::test_support::test_config;
use quantick_session::window_act::WindowAct;
use quantick_session::{HistoryAct, HistoryOutcome, SessionSnapshot};
use quantick_sources::recovery::{AutoRoll, Recovery};
use quantick_stores::{
    config::AppConfig,
    market_list::{MarketSnapshot, OpenChoice, SwitchTarget},
    symbol_catalog::SymbolCatalog,
    symbols_file::AddedSymbols,
};
use quantick_ui_model::command::{UiCommand, UiCommandPort};

use super::{CommandExecutor, execute};

struct FakeHost {
    config: AppConfig,
    added: AddedSymbols,
    symbols_path: PathBuf,
    acts: Vec<WindowAct>,
    act_result: bool,
    palette_present: bool,
    palette_shown: Vec<(String, Option<SwitchTarget>)>,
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
        }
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
        None
    }
    fn drawing_gesture_on(&self, _: &str, _: &str, _: &str) -> bool {
        false
    }
    fn carry_market_drawings(&mut self, _: &str, _: &str, _: &str) -> usize {
        0
    }
}

impl WorkspaceBookHost for FakeHost {}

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
