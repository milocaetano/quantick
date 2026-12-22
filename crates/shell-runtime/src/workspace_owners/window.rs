//! The window's surface acts, the market palette and the canvas over the
//! workspace's tabs: the `⋮` menu's acts (`WindowAct`), the palette's list,
//! catalog and tab moves and the `canvas.*` calls land here. The painted
//! things they reach, the dock, the toolbox, the windows table, the palette,
//! the indicator settings window, the window menu, the widget panes, the
//! floating charts' desktop, the rail magnet, the alert manager, the
//! assistant's popup and sound and the strategy conversation, are the
//! window's [`WindowChrome`].

use quantick_alerts::AlertError;
use quantick_chart::indicator_registry::TabSlot;
use quantick_chart::indicator_session::SlotId;
use quantick_chart::indicator_views::legend::LegendAction;
use quantick_chart::state::BarConfiguration;
use quantick_chart_interaction::tool_rail::ToolboxDock;
use quantick_control::error::ControlError;
use quantick_control_handlers::alerts::AlertDefinitionsPort;
use quantick_control_handlers::canvas::owner::CanvasOwner;
use quantick_control_handlers::market_palette::{MarketPaletteOwner, MarketTabs, TabOpening};
use quantick_control_handlers::notify::Attention;
use quantick_control_handlers::owner_fault::OwnerFault;
use quantick_control_handlers::strategy_describe::DescribeOwner;
use quantick_control_handlers::widgets::{WidgetError, WidgetOwner};
use quantick_control_handlers::window_act::WindowOwner;
use quantick_control_wire::alerts::{DrawingSelector, TargetResolveError};
use quantick_control_wire::drawing_magnet::RailMagnetPort;
use quantick_control_wire::notify::AgentPopup;
use quantick_control_wire::strategy_describe::{Command, Status};
use quantick_control_wire::widget::WidgetRead;
use quantick_control_wire::workspace::LayoutPickerResult;
use quantick_engine::civil::TzOffset;
use quantick_orderflow::ConfigDoor;
use quantick_session::pane_layers::FlowLayers;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_session::window_act::WindowAct;
use quantick_stores::config::AppConfig;
use quantick_stores::market_list::{MarketSnapshot, OpenChoice, SwitchTarget};
use quantick_stores::symbol_catalog::SymbolCatalog;
use quantick_ui_model::indicator_manager::LegendOutcome;
use quantick_ui_model::indicator_settings::Intent as SettingsIntent;
use quantick_ui_model::market_palette::Intent as PaletteIntent;
use quantick_ui_model::tab_record::{self, PaneRecordRead};
use quantick_workspace::arrangement::Arrangement;
use quantick_workspace::canvas::{CanvasCommand, CanvasRect, CanvasRefusal, CanvasState};
use quantick_workspace::canvas::{Drawn, LayoutPreset};
use quantick_workspace::canvas_layout::recipe_canvas;
use quantick_workspace::dock::DockTab;
use quantick_workspace::market_list::RecentMarkets;
use quantick_workspace::workspace_commit::DeskWrite;

use super::{WorkspaceOwners, live_recipe};
use crate::arrangement_adapter::ArrangementChrome;
use crate::indicator_ops;
use crate::layout_adapter::LayoutChrome;

/// What the window, palette and canvas owners need of the window's painted chrome.
pub trait WindowChrome<S: TabShell> {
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
    /// Whether the indicator settings window is open on any slot.
    fn indicator_settings_open(&self) -> bool;
    /// The markets the palette opened lately, newest first.
    fn recent_markets(&self) -> &RecentMarkets;
    /// Run `intent` through the market palette.
    fn show_palette(&mut self, intent: PaletteIntent);
    /// Open the window menu at the toolbar's list door; whether it is up.
    fn open_window_menu(&mut self) -> bool;
    /// The window's desktop origin, as `tab`'s floating charts last read it.
    fn float_origin(&self, tab: &Tab<S>) -> (f32, f32);
    /// The monitor holding `rect`, at `tab`'s floating charts' scale.
    fn float_monitor(&self, tab: &Tab<S>, rect: CanvasRect) -> Option<String>;
    /// Open or close the widget pane `id` when `open` says so, then what it
    /// paints over the active tab of `tabs`; an unknown `id` is refused.
    fn widget(
        &mut self,
        tabs: &mut Arrangement<Tab<S>>,
        reads: (&AppConfig, TzOffset),
        id: &str,
        open: Option<bool>,
    ) -> Result<WidgetRead, WidgetError>;
    /// Turn the rail magnet on or off; whether it moved.
    fn switch_rail_magnet(&mut self, on: bool) -> bool;
    /// Bring the alert manager up, revealing the dock it opens beside.
    fn open_alerts(&mut self);
    /// Open the assistant's popup; a second replaces the first.
    fn show_popup(&mut self, popup: AgentPopup);
    /// Ask for the attention sound; the reason it could not be made, if not.
    fn sound_alert(&mut self) -> Option<String>;
    /// Run one strategy conversation `command` on the focused chart of `tabs`.
    fn describe(
        &mut self,
        tabs: &mut Arrangement<Tab<S>>,
        command: Command,
    ) -> Result<Status, ControlError>;
}

/// The menu's surface acts: each lands on the owner the row's click reached.
impl<S: TabShell + 'static, C> WindowOwner for WorkspaceOwners<'_, S, C>
where
    S::Flow: FlowLayers + ConfigDoor,
    C: WindowChrome<S> + ArrangementChrome<S> + LayoutChrome<S>,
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
            WindowAct::LoadOlderCandles => {
                let tab_id = self.runtime.tabs.active_id();
                let act = quantick_session::Act::LoadOlderCandles { tab_id };
                self.runtime
                    .active_tab_mut()
                    .run_session(Some(self.config), act);
            }
        }
        true
    }
}

impl<S: TabShell + 'static, C> WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
    C: WindowChrome<S> + LayoutChrome<S>,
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
                super::apply_indicator_edit(self.runtime, &mut self.chrome, edit);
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
    C: WindowChrome<S> + ArrangementChrome<S>,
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

/// The palette lent to a call: this window's, always.
impl<'a, S: TabShell + 'static, C> From<WorkspaceOwners<'a, S, C>>
    for Option<Box<dyn MarketPaletteOwner + 'a>>
where
    S::Pane: PaneRecordRead,
    S::Flow: ConfigDoor,
    C: WindowChrome<S> + ArrangementChrome<S> + 'a,
{
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        Some(Box::new(owners))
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

/// The active tab's canvas, its saved workspace and its layout picker.
impl<S: TabShell + 'static, C: WindowChrome<S>> CanvasOwner for WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
{
    fn state(&self) -> &CanvasState {
        &self.runtime.active_tab().canvas.state
    }
    fn drawn(&self) -> Drawn {
        self.runtime.active_tab().canvas.drawn()
    }
    fn saved(&self) -> Option<CanvasState> {
        let book = self.runtime.workspace.files.book();
        book.saved_recipe(self.runtime.tabs.active_id())
            .map(recipe_canvas)
    }
    fn unsaved(&self) -> bool {
        let tab = self.runtime.tabs.active_id();
        let book = self.runtime.workspace.files.book();
        book.unsaved(tab, live_recipe(self.runtime, tab))
    }
    fn origin(&self) -> (f32, f32) {
        self.chrome.float_origin(self.runtime.active_tab())
    }
    fn monitor(&self, rect: CanvasRect) -> Option<String> {
        self.chrome.float_monitor(self.runtime.active_tab(), rect)
    }
    fn pick_layout(&mut self, preset: &'static LayoutPreset) {
        quantick_session::tab::layout::pick(self.runtime.active_tab_mut(), preset);
    }
    fn show_widget(&mut self, id: &'static str) -> Result<(), WidgetError> {
        self.widget(id, Some(true)).map(drop)
    }
    fn act(
        &mut self,
        saved: Option<&CanvasState>,
        command: CanvasCommand,
    ) -> Result<(bool, Option<u32>), CanvasRefusal> {
        let tab = &mut self.runtime.active_tab_mut().canvas;
        let drawn = tab.drawn();
        let columns = tab.column_painted();
        tab.mirror_split(columns);
        let acted = tab.state.execute(saved, drawn, command);
        tab.mirror_split(false);
        acted
    }
    fn open_window_menu(&mut self) -> bool {
        self.chrome.open_window_menu()
    }
    fn picker_read(&self) -> LayoutPickerResult {
        let book = self.runtime.workspace.files.book();
        let tab = self.runtime.tabs.active_id();
        let (workspace, _, marks) = book.canvas_layout(tab, self.state());
        let popovers = self.popovers;
        quantick_ui_model::layout_picker::read(
            &workspace,
            marks,
            popovers.picker(),
            popovers.projection().layout_open,
        )
    }
}

/// The widget panes over the workspace's tabs.
impl<S: TabShell + 'static, C: WindowChrome<S>> WidgetOwner for WorkspaceOwners<'_, S, C> {
    fn widget(&mut self, id: &str, open: Option<bool>) -> Result<WidgetRead, WidgetError> {
        let reads = (&*self.config, self.runtime.tz);
        self.chrome.widget(&mut self.runtime.tabs, reads, id, open)
    }
}

/// The panes lent to a widget call: this window's, always.
impl<'a, S: TabShell + 'static, C: WindowChrome<S> + 'a> From<WorkspaceOwners<'a, S, C>>
    for Option<Box<dyn WidgetOwner + 'a>>
{
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        Some(Box::new(owners))
    }
}

/// The canvas lent to a call: this window's, always.
impl<'a, S: TabShell + 'static, C: WindowChrome<S> + 'a> From<WorkspaceOwners<'a, S, C>>
    for Option<Box<dyn CanvasOwner + 'a>>
where
    S::Flow: ConfigDoor,
{
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        Some(Box::new(owners))
    }
}

/// The toolbox's magnet.
impl<S: TabShell + 'static, C: WindowChrome<S>> RailMagnetPort for WorkspaceOwners<'_, S, C> {
    fn switch_rail_magnet(&mut self, on: bool) -> bool {
        self.chrome.switch_rail_magnet(on)
    }
}

/// The alert book's owner, its targets resolved through the layout.
impl<S: TabShell + 'static, C> AlertDefinitionsPort for WorkspaceOwners<'_, S, C>
where
    C: WindowChrome<S> + LayoutChrome<S>,
{
    fn alert_open(&mut self) -> Result<(), AlertError> {
        self.chrome.open_alerts();
        Ok(())
    }
    fn alert_resolve_target(
        &mut self,
        selector: DrawingSelector,
    ) -> Result<quantick_alerts::DurableDrawingRef, TargetResolveError> {
        self.layout().resolve_alert_target(selector)
    }
    fn alert_runtime(&mut self) -> &mut quantick_stores::alerts::AlertRuntime {
        &mut self.runtime.alerts.core
    }
}

/// The assistant's three lanes: its popup, the window's toast and the sound.
impl<S: TabShell + 'static, C> Attention for WorkspaceOwners<'_, S, C>
where
    C: WindowChrome<S> + LayoutChrome<S>,
{
    fn show_popup(&mut self, popup: AgentPopup) {
        self.chrome.show_popup(popup);
    }
    fn show_toast(&mut self, message: String) {
        self.chrome.note(message, crate::metrics::instant_now());
    }
    fn sound_alert(&mut self) -> Option<String> {
        self.chrome.sound_alert()
    }
}

/// The strategy conversation, on the focused chart of the workspace's tabs.
impl<S: TabShell + 'static, C: WindowChrome<S>> DescribeOwner for WorkspaceOwners<'_, S, C> {
    fn describe(&mut self, command: Command) -> Result<Status, ControlError> {
        self.chrome.describe(&mut self.runtime.tabs, command)
    }
}
