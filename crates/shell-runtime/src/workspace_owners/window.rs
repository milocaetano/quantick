//! The window's surface acts and the market palette over the workspace's
//! tabs: the `⋮` menu's acts (`WindowAct`) and the palette's list, catalog
//! and tab moves land here. The painted things they reach, the dock, the
//! toolbox, the windows table, the palette and the indicator settings
//! window, are the window's [`WindowChrome`].

use quantick_chart::indicator_registry::TabSlot;
use quantick_chart::indicator_session::SlotId;
use quantick_chart::indicator_views::legend::LegendAction;
use quantick_chart::state::BarConfiguration;
use quantick_chart_interaction::tool_rail::ToolboxDock;
use quantick_control_handlers::market_palette::{MarketPaletteOwner, MarketTabs, TabOpening};
use quantick_control_handlers::owner_fault::OwnerFault;
use quantick_control_handlers::window_act::WindowOwner;
use quantick_orderflow::ConfigDoor;
use quantick_session::pane_layers::FlowLayers;
use quantick_session::tab_shell::TabShell;
use quantick_session::window_act::WindowAct;
use quantick_stores::market_list::{MarketSnapshot, OpenChoice, SwitchTarget};
use quantick_stores::symbol_catalog::SymbolCatalog;
use quantick_ui_model::indicator_manager::LegendOutcome;
use quantick_ui_model::indicator_settings::Intent as SettingsIntent;
use quantick_ui_model::market_palette::Intent as PaletteIntent;
use quantick_ui_model::tab_record::{self, PaneRecordRead};
use quantick_workspace::dock::DockTab;
use quantick_workspace::market_list::RecentMarkets;
use quantick_workspace::workspace_commit::DeskWrite;

use super::WorkspaceOwners;
use crate::arrangement_adapter::ArrangementChrome;
use crate::indicator_ops;
use crate::layout_adapter::LayoutChrome;

/// What the window and palette owners need of the window's painted chrome.
pub trait WindowChrome {
    /// Show the panels dock, or hide it.
    fn toggle_dock(&mut self);
    /// Open `tab` in the panels dock.
    fn open_dock_tab(&mut self, tab: DockTab);
    /// Seat the toolbox on `dock`'s edge.
    fn set_rail_dock(&mut self, dock: ToolboxDock);
    /// Show the toolbox, or hide it.
    fn toggle_rail(&mut self);
    /// Open the window `id` of the windows table; `false` when it was open.
    fn open_window(&mut self, id: &'static str) -> bool;
    /// Run `intent`, if any, through the indicator settings window, and
    /// answer the slot it is open on.
    fn indicator_settings(&mut self, intent: Option<SettingsIntent>) -> Option<TabSlot>;
    /// The markets the palette opened lately, newest first.
    fn recent_markets(&self) -> &RecentMarkets;
    /// Run `intent` through the market palette.
    fn show_palette(&mut self, intent: PaletteIntent);
}

/// The menu's surface acts: each lands on the owner the row's click reached.
impl<S: TabShell + 'static, C> WindowOwner for WorkspaceOwners<'_, S, C>
where
    S::Flow: FlowLayers + ConfigDoor,
    C: WindowChrome + ArrangementChrome<S> + LayoutChrome<S>,
{
    fn act(&mut self, act: WindowAct) -> bool {
        match act {
            WindowAct::ToggleDock => self.chrome.toggle_dock(),
            WindowAct::OpenDockTab(tab) => self.chrome.open_dock_tab(tab),
            WindowAct::SetToolboxDock(dock) => self.chrome.set_rail_dock(dock),
            WindowAct::ToggleToolbox => self.chrome.toggle_rail(),
            WindowAct::Open(id) => return self.chrome.open_window(id),
            WindowAct::CloseReplay => {
                let tab = self.runtime.active_tab_mut();
                return tab.close_replay(self.config).is_some();
            }
            WindowAct::ToggleContextCharts => {
                let canvas = &mut self.runtime.active_tab_mut().canvas;
                let open = !canvas.folds().0 && canvas.column_painted();
                return canvas.fold(false, open);
            }
            WindowAct::ToggleLegend => {
                let pane = self.runtime.active_tab_mut().focused_pane_mut();
                pane.legend_collapsed = !pane.legend_collapsed;
            }
            WindowAct::OpenIndicatorSettings(slot) => return self.open_indicator_settings(slot),
            WindowAct::ResetStartupDesk => return self.commit_desk(DeskWrite::Forget),
            WindowAct::OpenRecentDesk(path) => self.bundle().import_workspace_from(&path),
            WindowAct::RevealDesk => self.bundle().reveal_cockpit_home(),
        }
        true
    }
}

impl<S: TabShell + 'static, C> WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
    C: WindowChrome + LayoutChrome<S>,
{
    /// Open slot `slot`'s settings on the focused pane, as its legend row
    /// does; `true` once the settings window shows it.
    fn open_indicator_settings(&mut self, slot: u64) -> bool {
        let at = self.runtime.target_slot(SlotId(slot));
        let action = LegendAction::OpenSettings(at.slot);
        let intent = match indicator_ops::apply_legend_action(self.runtime, at.tab, at.side, action)
        {
            LegendOutcome::None => None,
            LegendOutcome::Settings(intent) => Some(intent),
            LegendOutcome::Edit(edit) => {
                if self.runtime.validate_target(edit.target()).is_ok() {
                    self.layout().apply_indicator_edit(edit);
                }
                None
            }
        };
        self.chrome.indicator_settings(intent) == Some(at)
    }
}

/// The palette's list, catalog and tab moves, over the workspace's tabs,
/// the config's markets and the symbols the trader added.
impl<S: TabShell + 'static, C> MarketPaletteOwner for WorkspaceOwners<'_, S, C>
where
    S::Pane: PaneRecordRead,
    S::Flow: ConfigDoor,
    C: WindowChrome + ArrangementChrome<S>,
{
    fn listed_markets(&self) -> MarketSnapshot {
        let lists = (&*self.config, &*self.added_symbols);
        let recent = self.chrome.recent_markets();
        let book = self.runtime.workspace.files.book();
        tab_record::market_snapshot(&self.runtime.tabs, lists, book, recent)
    }
    fn market_tabs(&mut self) -> Box<dyn MarketTabs + '_> {
        Box::new(self)
    }
    fn market_catalog(&mut self) -> SymbolCatalog<'_> {
        SymbolCatalog {
            config: &mut *self.config,
            added: &mut *self.added_symbols,
            path: self.runtime.workspace.files.symbols_path(),
        }
    }
    fn show_market_palette(&mut self, query: &str, target: Option<SwitchTarget>) {
        self.chrome.show_palette(PaletteIntent::open(query, target));
    }
}

/// The palette's tab moves, over the workspace's own arrangement.
impl<S: TabShell + 'static, C> MarketTabs for &mut WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
    C: ArrangementChrome<S>,
{
    fn focus_tab(&mut self, index: usize) {
        self.arrangement().focus_tab(index);
    }
    fn open_tab(&mut self, choice: &OpenChoice, bar: Option<BarConfiguration>) -> TabOpening {
        let spawn = self.spawn;
        let mut adapter = self.arrangement();
        let shown = adapter.tabs.active_index();
        let (feed, symbol) = (choice.feed_id.clone(), choice.symbol.clone());
        adapter.open_market(feed, symbol, bar, None, spawn);
        let default = quantick_engine::DEFAULT_TIME_INTERVAL_MS;
        let bars = &choice.context_bars;
        let timeframes = quantick_stores::ui_state::saved_context_intervals(bars, None, default);
        adapter.active_tab_mut().canvas.open_context_on(&timeframes);
        let tab = adapter.tabs.active_id();
        let sync = adapter.workspace.files.book_mut().sync_mut();
        sync.join(tab, choice.arrival());
        (choice.background).then(|| adapter.tabs.select(shown));
        Ok(tab)
    }
    fn set_flow_bar(&mut self, tab: u64, bar: BarConfiguration) -> Result<(), OwnerFault> {
        self.arrangement().set_flow_bar(tab, bar)
    }
}
