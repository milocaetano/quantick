//! How the shell opens, adopts, closes and cycles its market tabs, and puts
//! the saved chrome back: the arrangement's ordered effects over the tab
//! host, the stores beside it and the window's surfaces reached through
//! [`ArrangementChrome`]. Spawning a tab's feed stays with the shell that
//! owns the feed host: a new tab arrives here with its handle.

use quantick_chart::state::BarConfiguration;
use quantick_chart::style::ChartStyle;
use quantick_control_handlers::owner_fault::OwnerFault;
use quantick_control_wire::settings_sections::SwitchValues;
use quantick_engine::civil::TzOffset;
use quantick_session::HistorySettings;
use quantick_session::pane_layers::FlowLayers;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_session::workspace_menu::WorkspaceMenuState;
use quantick_stores::config::AppConfig;
use quantick_ui_model::chrome_tab_strip::{self as tab_strip, Action, Step};
use quantick_ui_model::indicator_manager::IndicatorManager;
use quantick_ui_model::tab_record::TabInheritance;
use quantick_ui_model::tool_rail::ToolboxDock;
use quantick_workspace::arrangement::strip::{MarketShown, StripSurface, TabKeys};
use quantick_workspace::arrangement::{Arrangement, ArrangementError, Effect, Transition};
use quantick_workspace::arrangement_document::SavedChrome;
use quantick_workspace::canvas_layout::PaneIdAllocator;
use quantick_workspace::dock::DockTab;

use quantick_orderflow::{ConfigDoor, LaneSide};
use quantick_ui_model::live_desk::LiveView;
use quantick_ui_model::replay_browser::State as ReplayState;
use quantick_ui_model::tab_record::ArrangementRead;
use quantick_workspace::workspace_commit::DeskWrite;

use crate::layout_adapter::{LayoutAdapter, LayoutChrome};
use crate::metrics::{instant_now, now, wall_clock_ms};
use crate::workspace_store::WorkspaceStore;

/// Record a closed live market tab for the Recent list, stamped in `tz`.
#[must_use]
pub fn closed_market<S: TabShell>(
    tab: &Tab<S>,
    tz: TzOffset,
) -> Option<quantick_workspace::market_list::ClosedMarket> {
    tab.link.replay.is_none().then(|| {
        let stamp = quantick_engine::civil::fmt_offset_minute(wall_clock_ms(), tz);
        quantick_workspace::market_list::ClosedMarket {
            feed_id: tab.core.feed_id.clone(),
            symbol: tab.core.symbol.clone(),
            at: stamp.get(11..).unwrap_or_default().to_owned(),
            price: quantick_ui_model::tab_record::last_price(&tab.flow_pane),
            bar: tab.flow_pane.chosen_spec().to_config_string(),
            context_bars: quantick_ui_model::tab_record::saved_tab_of(tab).context_bars,
        }
    })
}

/// The window's surfaces a tab or chrome gesture reaches beyond the layout
/// ones, lent by the shell that paints them. Called on gestures, never per
/// frame.
pub trait ArrangementChrome<S: TabShell>: LayoutChrome<S> {
    /// Show or hide the dock, on `tab` when the file names one it knows.
    fn restore_dock(&mut self, visible: bool, tab: Option<DockTab>);
    /// Dock the tool rail at `dock`, shown or not.
    fn set_rail(&mut self, dock: ToolboxDock, visible: bool);
    /// Star `tools` on the rail; the ids this build does not offer.
    fn set_favorites(&mut self, tools: &[String]) -> Vec<String>;
    /// Put the drawing inspector back where the trader left it.
    fn restore_inspector(&mut self, position: Option<[f32; 2]>);
    /// Whether `tab`'s flow pane band was on screen when last painted.
    fn flow_band_drawn(&self, tab: &Tab<S>) -> bool;
    /// The painted chrome a desk write records, read when a write asks.
    fn capture(&self) -> ChromeCapture<'_>;
    /// The strip let a tab go: the palette remembers the closed market;
    /// `tz` stamps it.
    fn settle_strip(&mut self, closed: Option<Tab<S>>, tz: TzOffset);
    /// The window's workspace menu, which a colour popover's call opens and
    /// acts on as a hand does.
    fn workspace_menu(&mut self) -> &mut WorkspaceMenuState;
    /// The scripted footprint hook: new tabs open with the footprint on.
    #[cfg(any(feature = "harness", feature = "test-support", test))]
    fn harness_footprint(&self) -> bool {
        false
    }
    /// The scripted zoom hook: new tabs open at this candle width.
    #[cfg(any(feature = "harness", feature = "test-support", test))]
    fn harness_candle_width(&self) -> Option<f32> {
        None
    }
}

/// The chrome's own states a saved desk speaks for: the rail and its
/// favourites, the dock, and where the inspector was left.
pub struct ChromeCapture<'a> {
    pub toolrail: &'a quantick_ui_model::tool_rail::State,
    pub dock: &'a quantick_ui_model::dock::State,
    pub inspector: &'a quantick_ui_model::drawing_chrome::inspector::State,
}

/// A borrowed chrome lends the same surfaces; see the [`LayoutChrome`] one.
impl<S: TabShell, T: ArrangementChrome<S> + ?Sized> ArrangementChrome<S> for &mut T {
    fn restore_dock(&mut self, visible: bool, tab: Option<DockTab>) {
        (**self).restore_dock(visible, tab);
    }
    fn set_rail(&mut self, dock: ToolboxDock, visible: bool) {
        (**self).set_rail(dock, visible);
    }
    fn set_favorites(&mut self, tools: &[String]) -> Vec<String> {
        (**self).set_favorites(tools)
    }
    fn restore_inspector(&mut self, position: Option<[f32; 2]>) {
        (**self).restore_inspector(position);
    }
    fn flow_band_drawn(&self, tab: &Tab<S>) -> bool {
        (**self).flow_band_drawn(tab)
    }
    fn capture(&self) -> ChromeCapture<'_> {
        (**self).capture()
    }
    fn settle_strip(&mut self, closed: Option<Tab<S>>, tz: TzOffset) {
        (**self).settle_strip(closed, tz);
    }
    fn workspace_menu(&mut self) -> &mut WorkspaceMenuState {
        (**self).workspace_menu()
    }
    #[cfg(any(feature = "harness", feature = "test-support", test))]
    fn harness_footprint(&self) -> bool {
        (**self).harness_footprint()
    }
    #[cfg(any(feature = "harness", feature = "test-support", test))]
    fn harness_candle_width(&self) -> Option<f32> {
        (**self).harness_candle_width()
    }
}

/// What the strip asks of the window: the palette opens?, and the tab a close took.
pub type StripAsk<S> = (bool, Option<Tab<S>>);

/// The arrangement's ports: the tabs, the stores a tab joins and leaves and
/// the chrome the saved arrangement speaks for. No application root is
/// reachable; the window's surfaces are `chrome`.
pub struct ArrangementAdapter<'a, S: TabShell + 'static, C: ArrangementChrome<S>> {
    pub tabs: &'a mut Arrangement<Tab<S>>,
    pub config: &'a AppConfig,
    pub style: &'a mut ChartStyle,
    pub pane_ids: &'a mut PaneIdAllocator,
    pub workspace: &'a mut WorkspaceStore,
    pub indicators: &'a mut IndicatorManager,
    pub tz: &'a mut TzOffset,
    pub switches: &'a mut SwitchValues,
    pub record_deals: &'a mut Option<bool>,
    pub history: &'a mut HistorySettings,
    pub surface: &'a mut StripSurface,
    pub chrome: C,
}

/// The market the strip shows: what Home compares later frames against.
pub fn market_shown<S: TabShell>(tabs: &Arrangement<Tab<S>>) -> MarketShown<'_> {
    let tab = &tabs[tabs.active_index()];
    MarketShown {
        tab_id: tabs.active_id(),
        label: tab.core.chip_label(),
        replaying: tab.link.replay.is_some(),
    }
}

/// Bring Home over the active market.
pub fn show_home<S: TabShell>(tabs: &Arrangement<Tab<S>>, surface: &mut StripSurface) {
    surface.show_home(market_shown(tabs));
}

impl<S: TabShell + 'static, C: ArrangementChrome<S>> ArrangementAdapter<'_, S, C>
where
    S::Flow: FlowLayers,
{
    /// Take a market that is already streaming as a new tab, and make it the
    /// active one, on what [`TabInheritance`] plans off the tab you were on.
    pub fn adopt_tab(
        &mut self,
        feed_id: String,
        symbol: String,
        feed: S::Handle,
        spec: Option<BarConfiguration>,
    ) {
        let opening = self.tabs.plan_open();
        self.adopt_planned_tab(feed_id, symbol, feed, spec, opening);
    }
    /// [`Self::adopt_tab`] on an opening plan made earlier; a stale plan opens nothing.
    pub fn adopt_planned_tab(
        &mut self,
        feed_id: String,
        symbol: String,
        feed: S::Handle,
        spec: Option<BarConfiguration>,
        opening: Transition,
    ) {
        if let Err(error) = self.tabs.validate_transition(&opening) {
            tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "TAB_OPEN_STALE_PLAN", ?error, action = "refuse_open", "the opening plan is no longer current");
            return;
        }
        let Effect::Append { id } = opening.effect() else {
            tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "TAB_OPEN_NOT_AN_APPEND", action = "refuse_open", "the opening plan does not append a tab");
            return;
        };
        let id = id.0;
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "TAB_OPENED",
            tab = id,
            feed = %feed_id,
            symbol = %symbol,
            tabs = self.tabs.len() + 1,
            action = "activate_new_tab",
            "opening a market in a new tab"
        );
        let declared = || self.config.startup_spec_for(&feed_id);
        let layouts = (!self.tabs.is_empty()).then(|| self.workspace.files.layouts().session());
        let inherit = TabInheritance::plan(self.active_tab(), spec, declared, self.style, layouts);
        let trades_dir = self.workspace.files.trades_dir().to_path_buf();
        let flow_pane_id = self.pane_ids.alloc();
        let now = now(instant_now());
        let mut tab = Tab::<S>::new(
            flow_pane_id,
            feed_id,
            symbol,
            inherit.spec,
            feed,
            trades_dir,
            now,
        );
        // The ticket settings are app-wide (`SharedSettings`): the new tab
        // starts with the ones the tab beside it carries.
        tab.paper.inherit_shared(&self.active_tab().paper);
        tab.flow_pane.request_opening_layout(inherit.layout);
        self.tabs.append(opening, tab);
        let config = self.config;
        self.active_tab_mut().core.refresh_chip_label(config);
        self.active_tab_mut().ensure_book_capture(config);
        let assets = self.workspace.files.bubble_assets();
        let active = self.tabs.active_index();
        self.tabs
            .runtime_mut(active)
            .bind_asset_bubbles(config, assets);
        self.active_tab_mut().apply_feed_declared_layout(config);
        let mut flow = self.active_tab_mut().flow_pane.layer_write();
        quantick_layers::apply_states(&mut flow, &inherit.layers);
        // The scripted footprint/zoom hooks reach tabs opened later too: the
        // replay tab a validation run autostarts is the tab the run means,
        // and it does not exist yet when the boot hooks fire.
        #[cfg(any(feature = "harness", feature = "test-support", test))]
        {
            let (footprint, width) = (
                self.chrome.harness_footprint(),
                self.chrome.harness_candle_width(),
            );
            let flow = &mut self.active_tab_mut().flow_pane;
            if footprint {
                flow.presentation.footprint.visible = true;
            }
            if let Some(px) = width {
                flow.model.viewport.open_at_px_per_bar(px);
            }
        }
        // After the declared layout ran: that is what decides whether the
        // new tab has a time pane to orient at all.
        let tab = self.active_tab_mut();
        for side in [LaneSide::Trail, LaneSide::Tape] {
            let flow = tab.flow_pane.price_view_mut(side);
            flow.set_inverted(inherit.flow_inverted);
            for time_pane in tab.time_panes.iter_mut() {
                let time = time_pane.price_view_mut(side);
                time.set_inverted(inherit.time_inverted);
            }
        }
    }
}

impl<S: TabShell + 'static, C: ArrangementChrome<S>> ArrangementAdapter<'_, S, C> {
    /// Close the tab at `index`, activating a neighbour, and answer the tab
    /// it took. The last tab stays: a window with no market has nothing to
    /// draw. Dropping the closed tab's feed handle and panes ends its feed
    /// thread and workers as their channels disconnect; no joins.
    pub fn close_tab(&mut self, index: usize) -> Option<Tab<S>> {
        let plan = self.tabs.plan_close(index).ok()?;
        match self.close_planned(plan) {
            Ok(tab) => Some(tab),
            Err(error) => {
                tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "TAB_CLOSE_STALE_PLAN", ?error, action = "refuse_close", "the closing plan was no longer current");
                None
            }
        }
    }
    /// Land a closing plan; owners beside the host forget the tab before it drops.
    pub fn close_planned(&mut self, plan: Transition) -> Result<Tab<S>, ArrangementError> {
        let closed = self.tabs.close_planned(plan)?;
        let runtime = &closed.runtime;
        tracing::info!(target: "quantick::app", schema_version = 1_u8, event_code = "TAB_CLOSED", tab = closed.id, feed = %runtime.core.feed_id, symbol = %runtime.core.symbol, tabs = self.tabs.len(), action = "drop_feed_and_workers", "closing a market tab");
        let (registry, files) = (&mut self.indicators.registry, &mut self.workspace.files);
        let panes = closed.runtime.panes().map(|(pane, _)| pane.id);
        quantick_ui_model::tab_lifetime::forget_tab(registry, files, closed.id, panes);
        Ok(closed.runtime)
    }
    /// Carry out what the tab strip asked for ([`tab_strip::step`]); see [`StripAsk`].
    pub fn apply_tab_action(&mut self, action: Action) -> StripAsk<S> {
        let market = || market_shown(self.tabs);
        match tab_strip::step(action, self.tabs.len(), market, self.surface) {
            Step::Select(index) => self.tabs.select(index),
            Step::Close { index, back_home } => {
                let closed = self.close_tab(index);
                if back_home {
                    show_home(self.tabs, self.surface);
                }
                return (false, closed);
            }
            Step::OpenPalette => return (true, None),
            Step::Stay => {}
        }
        (false, None)
    }
    /// Carry out the tab shortcuts ([`tab_strip::key_step`]). Answers as
    /// [`Self::apply_tab_action`] does.
    pub fn apply_tab_keys(&mut self, keys: TabKeys) -> StripAsk<S> {
        let market = || market_shown(self.tabs);
        let keys = tab_strip::key_step(keys, market, self.surface);
        if keys.next {
            self.cycle_tab(1);
        }
        if keys.previous {
            self.cycle_tab(-1);
        }
        (keys.new_tab, None)
    }
    /// Move tabs along the strip with the core's existing positional wrap.
    pub fn cycle_tab(&mut self, delta: isize) {
        self.tabs.cycle(delta);
    }
    /// Put the chrome back — the mirror of the capture half that produced it.
    ///
    /// One function because there are two callers and no way for the compiler
    /// to notice when only one of them learns a new field: the startup
    /// workspace and a named bookmark describe the same thing, and
    /// [`NamedArrangement`] says so in as many words. Restoring them
    /// through two copies of the same eight lines is how a field comes to
    /// persist but never come back from a bookmark — a bug with no compile
    /// error behind it.
    ///
    /// The starred tools are the one thing it does not speak for: they live at
    /// the file's own level rather than inside an arrangement
    /// ([`Workspace::favorite_tools`]), precisely so that opening a
    /// bookmark cannot rearrange the rail the trader curated.
    ///
    /// [`NamedArrangement`]: quantick_workspace::workspace_document::NamedArrangement
    /// [`Workspace::favorite_tools`]: quantick_workspace::workspace_document::Workspace::favorite_tools
    pub fn restore_chrome(&mut self, chrome: &SavedChrome) {
        *self.tz = TzOffset::new(chrome.timezone_minutes);
        let dock_tab = chrome.dock_tab.and_then(DockTab::from_saved);
        self.chrome.restore_dock(chrome.dock_visible, dock_tab);
        self.tabs.set_panel_folds(chrome.orderflow_folds.clone());
        let rail = quantick_ui_model::tool_rail::rail_dock(chrome.rail_dock);
        self.chrome.set_rail(rail, chrome.rail_visible);
        *self.switches =
            SwitchValues::of(|switch| chrome.switch(switch.id()).unwrap_or(switch.row().default));
        *self.record_deals = chrome.record_deals;
        self.history.restore_saved(
            chrome.progressive_history,
            chrome.history_reach_span_minutes,
            chrome.history_reach.as_deref(),
            chrome.venue_lead_in,
        );
        self.chrome.restore_inspector(chrome.inspector_position);
    }
    /// The layout adapter over these tabs and stores, lending this chrome.
    pub fn layout(&mut self) -> LayoutAdapter<'_, S, &mut C> {
        let (store, book) = self.workspace.files.layouts_with_book();
        LayoutAdapter {
            active: self.tabs.active_index(),
            tabs: &mut *self.tabs,
            indicators: &mut *self.indicators,
            store,
            book,
            chrome: &mut self.chrome,
        }
    }
    /// Run `write` over the live window and note what it answers; `true`
    /// once it reached the disk. `WorkspaceFiles::commit` decides and writes;
    /// `replay` is the replay browser's standing pick beside the chrome.
    pub fn commit_desk(&mut self, replay: &ReplayState, write: DeskWrite) -> bool
    where
        S::Flow: ConfigDoor,
    {
        let chrome = self.chrome.capture();
        let live = LiveView {
            arrangement: ArrangementRead {
                tabs: &*self.tabs,
                config: self.config,
                toolrail: chrome.toolrail,
                tz: &*self.tz,
                dock: chrome.dock,
                switches: &*self.switches,
                record_deals: *self.record_deals,
                history: &*self.history,
                inspector: chrome.inspector,
            },
            replay,
        };
        let answer = self.workspace.files.commit(write, &live);
        if let Some(note) = answer.note {
            self.chrome.note(note, instant_now());
        }
        answer.written
    }
    fn active_tab(&self) -> &Tab<S> {
        &self.tabs[self.tabs.active_index()]
    }
    pub fn active_tab_mut(&mut self) -> &mut Tab<S> {
        self.tabs.runtime_mut(self.tabs.active_index())
    }
    /// Work out which remembered workspace files are still there.
    ///
    /// Called when the list changes, never from the menu body — see
    /// `WorkspaceFiles::recent_on_disk`. The stored list keeps every entry: a file on
    /// a drive that is merely unplugged today comes back when it is plugged
    /// in, and only the menu is filtered.
    pub fn refresh_recent_workspaces(&mut self) {
        let existing =
            quantick_stores::bundle::existing_recent(self.workspace.files.session().recent());
        self.workspace.files.set_recent_on_disk(existing);
    }
    /// Bring the tab at `index` forward, off Home.
    pub fn focus_tab(&mut self, index: usize) {
        self.tabs.select(index);
        self.surface.show_market();
    }
    /// Put tab `tab`'s flow pane on `bar`, as its bars menu does.
    pub fn set_flow_bar(&mut self, tab: u64, bar: BarConfiguration) -> Result<(), OwnerFault> {
        let tab =
            (self.tabs.by_id_mut(tab)).ok_or_else(|| OwnerFault::new("The tab has closed"))?;
        let set = tab.set_pane_bar_spec(0, bar);
        set.map(drop).map_err(|e| OwnerFault::new(e.to_string()))
    }
}

#[cfg(test)]
#[path = "arrangement_adapter_tests.rs"]
pub(crate) mod arrangement_adapter_tests;
