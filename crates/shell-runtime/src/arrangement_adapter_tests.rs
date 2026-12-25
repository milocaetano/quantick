#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The arrangement adapter over session tabs on the test shell, its chrome a
//! recording fake: adopting a market, closing on a plan, the strip's actions
//! and keys against Home, the harness hooks a later tab meets and the chrome
//! a saved arrangement puts back.

use std::time::Instant;

use quantick_chart::state::{BarConfiguration, BarSpec};
use quantick_chart::style::ChartStyle;
use quantick_chart_interaction::pane::PaneSide;
use quantick_engine::civil::TzOffset;
use quantick_layers::ChartLayer;
use quantick_session::HistorySettings;
use quantick_session::tab::Tab;
use quantick_session::tab::test_support::{FakePort, TestShell, TestTab, test_config};
use quantick_session::tab_core::Now;
use quantick_session::workspace_menu::WorkspaceMenuState;
use quantick_stores::config::AppConfig;
use quantick_stores::paths::ResolvedStorePaths;
use quantick_stores::script_library::ScriptLibrary;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_ui_model::chrome_tab_strip::Action;
use quantick_ui_model::indicator_manager::IndicatorManager;
use quantick_ui_model::layout_dialogs::{self, Effects, Intent, Model};
use quantick_ui_model::tool_rail::ToolboxDock;
use quantick_workspace::arrangement::strip::{StripSurface, TabKeys};
use quantick_workspace::arrangement::{Arrangement, TabId};
use quantick_workspace::arrangement_document::{SavedChrome, SavedRailDock};
use quantick_workspace::canvas_layout::PaneIdAllocator;
use quantick_workspace::dock::DockTab;
use quantick_workspace::layout_document::LayoutBook;
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::lifetime::WorkspaceId;

use quantick_control_wire::settings_sections::{SettingSwitch, SwitchValues};

use super::{ArrangementAdapter, ArrangementChrome, ChromeCapture, show_home};
use crate::layout_adapter::LayoutChrome;
use crate::workspace_owners::ThemeChrome;
use crate::workspace_store::WorkspaceStore;

quantick_test_support::scratch!();

/// What the adapter asked of the window's chrome, and the hooks it answers.
#[derive(Default)]
pub(crate) struct Chrome {
    pub(crate) notes: Vec<String>,
    pub(crate) dock: Option<(bool, Option<DockTab>)>,
    rail: Option<(ToolboxDock, bool)>,
    pub(crate) inspector: Option<Option<[f32; 2]>>,
    pub(crate) favorites: Option<Vec<String>>,
    footprint: bool,
    /// The symbols of the tabs the strip let go.
    pub(crate) closed: Vec<String>,
    menu: WorkspaceMenuState,
    /// The flow band was off screen when last painted.
    pub(crate) flow_band_hidden: bool,
    candle_width: Option<f32>,
    pub(crate) dialogs: layout_dialogs::State,
    pub(crate) rail_state: quantick_ui_model::tool_rail::State,
    dock_state: quantick_ui_model::dock::State,
    inspector_state: quantick_ui_model::drawing_chrome::inspector::State,
}

impl LayoutChrome<TestShell> for Chrome {
    fn note(&mut self, message: String, _now: Instant) {
        self.notes.push(message);
    }
    fn context_pane_moved(&mut self, _tab: u64, _from: usize, _to: usize) {}
    fn leave_inline_edit(&mut self, _tabs: &mut Arrangement<TestTab>, _tab: u64, _side: PaneSide) {}
    fn layout_dialog(&mut self, intent: Intent) -> Effects {
        <Model as quantick_ui_model::Model>::update(&mut self.dialogs, intent)
    }
}

impl ThemeChrome for Chrome {
    fn publish_theme(&mut self, _: &quantick_appearance::Appearance) {}
}

impl ArrangementChrome<TestShell> for Chrome {
    fn restore_dock(&mut self, visible: bool, tab: Option<DockTab>) {
        self.dock = Some((visible, tab));
    }
    fn set_rail(&mut self, dock: ToolboxDock, visible: bool) {
        self.rail = Some((dock, visible));
    }
    fn set_favorites(&mut self, tools: &[String]) -> Vec<String> {
        self.favorites = Some(tools.to_vec());
        Vec::new()
    }
    fn restore_inspector(&mut self, position: Option<[f32; 2]>) {
        self.inspector = Some(position);
    }
    fn flow_band_drawn(&self, _tab: &TestTab) -> bool {
        !self.flow_band_hidden
    }
    fn settle_strip(&mut self, closed: Option<Tab<TestShell>>, _tz: TzOffset) {
        self.closed.extend(closed.map(|tab| tab.core.symbol));
    }
    fn workspace_menu(&mut self) -> &mut WorkspaceMenuState {
        &mut self.menu
    }
    fn capture(&self) -> ChromeCapture<'_> {
        ChromeCapture {
            toolrail: &self.rail_state,
            dock: &self.dock_state,
            inspector: &self.inspector_state,
        }
    }
    fn harness_footprint(&self) -> bool {
        self.footprint
    }
    fn harness_candle_width(&self) -> Option<f32> {
        self.candle_width
    }
}

/// One `binance`/`TESTUSDT` tab on 50-tick bars, and every owner the
/// adapter lends beside it.
pub(crate) struct Desk {
    _dir: ScratchDir,
    pub(crate) tabs: Arrangement<TestTab>,
    pub(crate) config: AppConfig,
    style: ChartStyle,
    pane_ids: PaneIdAllocator,
    pub(crate) workspace: WorkspaceStore,
    indicators: IndicatorManager,
    pub(crate) tz: TzOffset,
    switches: SwitchValues,
    record_deals: Option<bool>,
    history: HistorySettings,
    surface: StripSurface,
    pub(crate) chrome: Chrome,
}

fn now() -> Now {
    Now {
        at: Instant::now(),
        wall_ms: 0,
    }
}

impl Desk {
    pub(crate) fn new() -> Self {
        let dir = ScratchDir::new("arrangement-adapter");
        let mut pane_ids = PaneIdAllocator::new();
        let (feed, symbol, trades) = ("binance".into(), "TESTUSDT".into(), dir.join("trades"));
        let port = FakePort::default();
        let tab = Tab::new(
            pane_ids.alloc(),
            feed,
            symbol,
            BarSpec::Tick(50),
            port,
            trades.clone(),
            now(),
        );
        let paths = ResolvedStorePaths {
            symbols: dir.join("symbols.toml"),
            chart_layers: dir.join("chart-layers.toml"),
            footprint_settings: dir.join("footprint.toml"),
            indicator_presets: dir.join("indicator-presets.toml"),
            ui_state: dir.join("ui-state.toml"),
            bubble_assets: dir.join("bubble-assets.toml"),
        };
        let layouts = LayoutStore::new(
            LayoutBook::starter(Vec::new()),
            dir.join("layouts.toml"),
            false,
        );
        let book = dir.join("workspaces.toml");
        let workspace =
            WorkspaceStore::new(paths, layouts, trades, dir.join("paper-state.toml"), |_| {
                WorkspaceBookStore::open_at(book)
            });
        let presets = dir.join("indicator-presets.toml");
        let indicators =
            IndicatorManager::new(WorkspaceId(1), ScriptLibrary::default(), &presets, now().at);
        Self {
            _dir: dir,
            tabs: Arrangement::new(WorkspaceId(1), TabId(0), tab),
            config: test_config(),
            style: ChartStyle::default(),
            pane_ids,
            workspace,
            indicators,
            tz: TzOffset::default(),
            switches: SwitchValues::of(|_| false),
            record_deals: None,
            history: HistorySettings {
                progressive_history: true,
                history_reach: Default::default(),
                history_reach_span_minutes: 300,
                venue_lead_in: false,
            },
            surface: StripSurface::default(),
            chrome: Chrome::default(),
        }
    }

    pub(crate) fn adapter(&mut self) -> ArrangementAdapter<'_, TestShell, &mut Chrome> {
        ArrangementAdapter {
            tabs: &mut self.tabs,
            config: &self.config,
            style: &mut self.style,
            pane_ids: &mut self.pane_ids,
            workspace: &mut self.workspace,
            indicators: &mut self.indicators,
            tz: &mut self.tz,
            switches: &mut self.switches,
            record_deals: &mut self.record_deals,
            history: &mut self.history,
            surface: &mut self.surface,
            chrome: &mut self.chrome,
        }
    }

    /// Adopt `symbol` on `binance` as a new tab, on `bar` if asked.
    pub(crate) fn adopt(&mut self, symbol: &str, bar: Option<BarConfiguration>) {
        let symbol = symbol.to_owned();
        (self.adapter()).adopt_tab("binance".into(), symbol, FakePort::default(), bar);
    }

    fn spec(&self, index: usize) -> String {
        self.tabs[index]
            .flow_pane
            .series
            .state
            .spec()
            .to_config_string()
    }
}

/// A market adopted beside the active tab lands after it, active, on its own
/// tab and pane ids — the same market twice too — and on the bar the tab
/// beside it shows unless another was asked.
#[test]
fn an_adopted_market_opens_active_on_its_own_ids_and_the_bar_beside_it() {
    let mut desk = Desk::new();
    desk.adopt("TESTUSDT", None);
    assert_eq!((desk.tabs.len(), desk.tabs.active_index()), (2, 1));
    assert_eq!(desk.tabs[1].core.symbol, desk.tabs[0].core.symbol);
    assert_ne!(desk.tabs.id_at(0), desk.tabs.id_at(1));
    assert_ne!(desk.tabs[0].flow_pane.id, desk.tabs[1].flow_pane.id);
    assert_eq!(desk.spec(1), desk.spec(0), "the bar of the tab beside it");
    assert!(
        !desk.tabs[1].core.chip_label().is_empty(),
        "the chip is labelled"
    );

    desk.adopt("ETHUSDT", Some(BarSpec::Tick(77).into()));
    assert_eq!(desk.spec(2), "tick:77", "an asked bar wins");
    assert_eq!(desk.tabs.active_index(), 2);
}

/// A new tab takes the live layer states of the tab beside it — what is on
/// screen now, not what any file once said.
#[test]
fn a_new_tab_inherits_the_live_layers_of_the_tab_beside_it() {
    let mut desk = Desk::new();
    let mut actions = quantick_layers::LayerActions::default();
    let flow = &mut desk.tabs.runtime_mut(0).flow_pane;
    flow.set_layer_visible(ChartLayer::Crosshair, false, &mut actions);
    desk.adopt("ETHUSDT", None);
    let read = desk.tabs[1].flow_pane.layer_read();
    assert!(!read.visible(ChartLayer::Crosshair, &desk.style));
}

/// A plan the arrangement has moved past opens nothing.
#[test]
fn a_stale_opening_plan_opens_nothing() {
    let mut desk = Desk::new();
    let stale = desk.tabs.plan_open();
    desk.adopt("ETHUSDT", None);
    let (symbol, port) = ("SOLUSDT".to_owned(), FakePort::default());
    (desk.adapter()).adopt_planned_tab("binance".into(), symbol, port, None, stale);
    assert_eq!(desk.tabs.len(), 2);
}

/// The scripted footprint and zoom hooks reach a tab opened after boot.
#[test]
fn the_harness_hooks_reach_a_tab_opened_later() {
    let mut desk = Desk::new();
    desk.adopt("ETHUSDT", None);
    assert!(!desk.tabs[1].flow_pane.presentation.footprint.visible);
    (desk.chrome.footprint, desk.chrome.candle_width) = (true, Some(9.0));
    desk.adopt("SOLUSDT", None);
    let flow = &desk.tabs[2].flow_pane;
    assert!(flow.presentation.footprint.visible);
    assert_eq!(flow.model.viewport.px_per_bar(), 9.0);
}

/// The last tab stays; a closing plan lands once and a retry of it is refused.
#[test]
fn the_last_tab_stays_and_a_closing_plan_lands_once() {
    let mut desk = Desk::new();
    assert!(desk.adapter().close_tab(0).is_none(), "the last tab stays");
    desk.adopt("ETHUSDT", None);
    let plan = desk.tabs.plan_close(1).unwrap();
    let retry = desk.tabs.plan_close(1).unwrap();
    let closed = desk.adapter().close_planned(plan).unwrap();
    assert_eq!(closed.core.symbol, "ETHUSDT");
    assert!(desk.adapter().close_planned(retry).is_err());
    assert_eq!((desk.tabs.len(), desk.tabs.active_index()), (1, 0));
}

/// Closing a chip from Home stays on Home; activating one leaves it; `+`
/// asks for the palette.
#[test]
fn a_close_from_home_stays_on_home_and_a_chip_leaves_it() {
    let mut desk = Desk::new();
    desk.adopt("ETHUSDT", None);
    show_home(&desk.tabs, &mut desk.surface);
    let active = desk.tabs.active_index();
    let (palette, closed) = desk.adapter().apply_tab_action(Action::Close(active));
    assert!(!palette);
    assert_eq!(closed.expect("the closed tab").core.symbol, "ETHUSDT");
    assert_eq!(desk.tabs.len(), 1);
    assert!(desk.surface.is_home());

    desk.adopt("ETHUSDT", None);
    let (palette, closed) = desk.adapter().apply_tab_action(Action::Activate(0));
    assert!(!palette && closed.is_none());
    assert_eq!(desk.tabs.active_index(), 0);
    assert!(!desk.surface.is_home());
    assert!(
        desk.adapter().apply_tab_action(Action::New).0,
        "+ opens the palette"
    );
}

/// On Home the close key closes nothing and a cycle lands on the market Home
/// left; off Home a cycle moves.
#[test]
fn on_home_a_cycle_returns_to_the_market_it_left() {
    let mut desk = Desk::new();
    desk.adopt("ETHUSDT", None);
    let active = desk.tabs.active_id();
    show_home(&desk.tabs, &mut desk.surface);
    let keys = TabKeys::default();
    desk.adapter().apply_tab_keys(TabKeys {
        close_tab: true,
        ..keys
    });
    assert_eq!(desk.tabs.len(), 2, "the close key closes nothing on Home");
    desk.adapter()
        .apply_tab_keys(TabKeys { next: true, ..keys });
    assert!(!desk.surface.is_home());
    assert_eq!(
        desk.tabs.active_id(),
        active,
        "the cycle lands where it left"
    );
    desk.adapter()
        .apply_tab_keys(TabKeys { next: true, ..keys });
    assert_ne!(desk.tabs.active_id(), active);
    assert!(
        desk.adapter()
            .apply_tab_keys(TabKeys {
                new_tab: true,
                ..keys
            })
            .0
    );
}

/// Focusing a tab leaves Home; a bar for a tab that has closed is refused.
#[test]
fn a_focus_leaves_home_and_a_closed_tab_takes_no_bar() {
    let mut desk = Desk::new();
    desk.adopt("ETHUSDT", None);
    show_home(&desk.tabs, &mut desk.surface);
    desk.adapter().focus_tab(0);
    assert!(!desk.surface.is_home());
    assert_eq!(desk.tabs.active_index(), 0);
    assert!(
        desk.adapter()
            .set_flow_bar(99, BarSpec::Tick(9).into())
            .is_err()
    );
    let id = desk.tabs.id_at(1);
    desk.adapter()
        .set_flow_bar(id, BarSpec::Tick(9).into())
        .unwrap();
    assert_eq!(desk.spec(1), "tick:9");
}

/// A saved chrome puts the timezone, readings and history back on the
/// adapter's owners and the dock, rail and inspector on the window's.
#[test]
fn restoring_the_chrome_reaches_every_owner() {
    let mut desk = Desk::new();
    let mut chrome = SavedChrome::new(-180, true, false, SavedRailDock::Top, true);
    chrome.record_deals = Some(true);
    chrome.inspector_position = Some([12.0, 34.0]);
    chrome.progressive_history = false;
    desk.adapter().restore_chrome(&chrome);
    assert_eq!(desk.tz, TzOffset::new(-180));
    assert!(desk.switches.on(SettingSwitch::PerfReadings));
    assert_eq!(desk.record_deals, Some(true));
    assert!(!desk.history.progressive_history);
    assert_eq!(desk.chrome.dock, Some((true, None)));
    assert_eq!(desk.chrome.rail, Some((ToolboxDock::Top, false)));
    assert_eq!(desk.chrome.inspector, Some(Some([12.0, 34.0])));
    assert!(desk.chrome.notes.is_empty());
}
