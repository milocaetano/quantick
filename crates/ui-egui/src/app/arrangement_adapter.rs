//! Arrangement shell: named runtime, document and chrome ports, never the app root.
use super::ArrangementHost;
use crate::shell::Tab;
use crate::state::BarConfiguration;
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use quantick_control_handlers::market_palette::TabOpening;
use quantick_control_handlers::owner_fault::OwnerFault;
use quantick_engine::civil::TzOffset;
use quantick_feed::{self as feed, FeedHandle};
use quantick_stores::config::AppConfig;
use quantick_stores::ui_state;
use quantick_ui_model::chrome_tab_strip::{self as tab_strip, Step};
use quantick_ui_model::tab_record::{self, TabInheritance};
use quantick_workspace::market_list::OpenChoice;

use crate::toolrail::ToolRailExt as _;
pub(crate) struct ArrangementAdapter<'a> {
    pub(super) tabs: &'a mut ArrangementHost,
    pub(super) config: &'a AppConfig,
    pub(super) style: &'a mut crate::style::ChartStyle,
    pub(super) pane_ids: &'a mut crate::canvas_layout::PaneIdAllocator,
    pub(super) workspace: &'a mut quantick_shell_runtime::workspace_store::WorkspaceStore,
    pub(super) indicators: &'a mut super::indicator_manager::IndicatorState,
    #[cfg(any(feature = "scenario-harness", test))]
    pub(super) harness: &'a crate::harness::Harness,
    pub(super) toolrail: &'a mut crate::toolrail::ToolRail,
    pub(super) tz: &'a mut TzOffset,
    pub(super) dock: &'a mut crate::surfaces::dock::DockSurface,
    pub(super) show_perf: &'a mut bool,
    pub(super) record_deals: &'a mut Option<bool>,
    pub(super) history: &'a mut quantick_session::HistorySettings,
    pub(super) drawing_chrome: &'a mut crate::surfaces::DrawingChromeSurface,
    pub(super) toast: &'a mut crate::surfaces::ToastSurface,
    pub(super) surface: &'a mut quantick_workspace::arrangement::strip::StripSurface,
}

/// What the strip asks of the window: the palette opens?, and the tab a close took.
pub(super) type StripAsk = (bool, Option<Tab>);

/// The arrangement's read half over the window's tabs.
pub(crate) type ArrangementRead<'a> = tab_record::ArrangementRead<'a, Tab>;

impl ArrangementAdapter<'_> {
    /// Open `feed_id`/`symbol` in a new tab and make it active.
    ///
    /// Opening a market a tab already holds is allowed — two views of one
    /// book are a legitimate thing to want. For MetaTrader that means two
    /// listeners on one port, and the second one loses the bind: that tab
    /// shows the bridge's own bind-failure notice, which is the honest answer
    /// and the reason `[metatrader.ports]` maps a port per symbol.
    pub(super) fn open_tab(
        &mut self,
        feed_id: String,
        symbol: String,
        spec: Option<BarConfiguration>,
    ) {
        self.open_with_plan(feed_id, symbol, spec, None);
    }
    pub(super) fn open_with_plan(
        &mut self,
        feed_id: String,
        symbol: String,
        spec: Option<BarConfiguration>,
        opening: Option<quantick_workspace::arrangement::Transition>,
    ) {
        if let Some(plan) = &opening
            && let Err(error) = self.tabs.validate_transition(plan)
        {
            tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "TAB_OPEN_STALE_PLAN", ?error, action = "refuse_open", "the opening plan is no longer current");
            return;
        }

        let Some(provider) = self.config.provider_of(&feed_id) else {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "TAB_OPEN_UNKNOWN_FEED",
                feed = %feed_id,
                action = "ignore_request",
                "asked to open a feed the config does not have"
            );
            return;
        };
        // One feed per tab, resolved per symbol: a MetaTrader tab binds the
        // port `[metatrader.ports]` maps its symbol to (`endpoint_for`), so two
        // MT5 tabs on different symbols listen on different ports and each
        // finds its own bridge. Two tabs on the *same* MT5 symbol is allowed
        // and means one port for two listeners: the second loses the bind and
        // shows the feed's own MT5_BIND_FAILED notice, which is the honest
        // answer rather than a silently dead chart.
        let (mt, shelf) = (
            &self.config.metatrader,
            quantick_shell_runtime::paper_home::shelf_dir(),
        );
        let plugin = self.config.plugin_id_of(&feed_id);
        let handle = feed::spawn_for_feed(provider, plugin, &symbol, mt, shelf);
        match opening {
            Some(plan) => self.adopt_planned_tab(feed_id, symbol, handle, spec, plan),
            None => self.adopt_tab(feed_id, symbol, handle, spec),
        }
    }
    /// Take a market that is already streaming as a new tab, and make it the
    /// active one, on what [`TabInheritance`] plans off the tab you were on.
    pub(super) fn adopt_tab(
        &mut self,
        feed_id: String,
        symbol: String,
        feed: FeedHandle,
        spec: Option<BarConfiguration>,
    ) {
        let opening = self.tabs.plan_open();
        self.adopt_planned_tab(feed_id, symbol, feed, spec, opening);
    }
    fn adopt_planned_tab(
        &mut self,
        feed_id: String,
        symbol: String,
        feed: FeedHandle,
        spec: Option<BarConfiguration>,
        opening: quantick_workspace::arrangement::Transition,
    ) {
        if let Err(error) = self.tabs.validate_transition(&opening) {
            tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "TAB_OPEN_STALE_PLAN", ?error, action = "refuse_open", "the opening plan is no longer current");
            return;
        }
        let quantick_workspace::arrangement::Effect::Append { id } = opening.effect() else {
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
        let mut tab = Tab::new(
            flow_pane_id,
            feed_id,
            symbol,
            inherit.spec,
            feed,
            trades_dir,
            quantick_shell_runtime::metrics::now(quantick_shell_runtime::metrics::instant_now()),
        );
        // The ticket settings are app-wide (`SharedSettings`): the new tab
        // starts with the ones the tab beside it carries.
        tab.paper.inherit_shared(&self.active_tab().paper);
        tab.flow_pane.request_opening_layout(inherit.layout);
        self.tabs.append(opening, tab);
        let config = self.config.clone();
        self.active_tab_mut().core.refresh_chip_label(&config);
        self.active_tab_mut().ensure_book_capture(&config);
        let assets = self.workspace.files.bubble_assets();
        self.tabs
            .runtime_mut(self.tabs.active_index())
            .bind_asset_bubbles(&config, assets);
        self.active_tab_mut().apply_feed_declared_layout(&config);
        let mut flow = self.active_tab_mut().flow_pane.layer_write();
        quantick_layers::apply_states(&mut flow, &inherit.layers);
        // The scripted footprint/zoom hooks reach tabs opened later too: the
        // replay tab a validation run autostarts is the tab the run means,
        // and it does not exist yet when the boot hooks fire.
        #[cfg(any(feature = "scenario-harness", test))]
        {
            if self.harness.footprint() {
                self.active_tab_mut()
                    .flow_pane
                    .presentation
                    .footprint
                    .visible = true;
            }
            if let Some(px) = self.harness.candle_width() {
                self.active_tab_mut()
                    .flow_pane
                    .model
                    .viewport
                    .open_at_px_per_bar(px);
            }
        }
        // After the declared layout ran: that is what decides whether the
        // new tab has a time pane to orient at all.
        let tab = self.active_tab_mut();
        tab.flow_pane.price_view.set_inverted(inherit.flow_inverted);
        for time_pane in tab.time_panes.iter_mut() {
            time_pane.price_view.set_inverted(inherit.time_inverted);
        }
    }
    /// Close the tab at `index`, activating a neighbour, and answer the tab
    /// it took. The last tab stays: a window with no market has nothing to
    /// draw. Dropping the closed tab's `FeedHandle` and panes ends its feed
    /// thread and workers as their channels disconnect; no joins.
    pub(super) fn close_tab(&mut self, index: usize) -> Option<Tab> {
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
    pub(super) fn close_planned(
        &mut self,
        plan: quantick_workspace::arrangement::Transition,
    ) -> Result<Tab, quantick_workspace::arrangement::ArrangementError> {
        let closed = self.tabs.close_planned(plan)?;
        let runtime = &closed.runtime;
        tracing::info!(target: "quantick::app", schema_version = 1_u8, event_code = "TAB_CLOSED", tab = closed.id, feed = %runtime.core.feed_id, symbol = %runtime.core.symbol, tabs = self.tabs.len(), action = "drop_feed_and_workers", "closing a market tab");
        let (registry, files) = (&mut self.indicators.registry, &mut self.workspace.files);
        let panes = closed.runtime.panes().map(|(pane, _)| pane.id);
        quantick_ui_model::tab_lifetime::forget_tab(registry, files, closed.id, panes);
        Ok(closed.runtime)
    }
    /// Carry out what the tab strip asked for ([`tab_strip::step`]); see [`StripAsk`].
    pub(super) fn apply_tab_action(&mut self, action: crate::tabstrip::TabAction) -> StripAsk {
        let market = || super::home_wiring::market_shown(self.tabs);
        match tab_strip::step(action, self.tabs.len(), market, self.surface) {
            Step::Select(index) => self.tabs.select(index),
            Step::Close { index, back_home } => {
                let closed = self.close_tab(index);
                if back_home {
                    super::home_wiring::show_home(self.tabs, self.surface);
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
    pub(super) fn apply_tab_keys(
        &mut self,
        keys: quantick_workspace::arrangement::strip::TabKeys,
    ) -> StripAsk {
        let market = || super::home_wiring::market_shown(self.tabs);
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
    pub(super) fn cycle_tab(&mut self, delta: isize) {
        self.tabs.cycle(delta);
    }
    /// Put the chrome back — the mirror of the [`Self::capture_arrangement`]
    /// half that produced it.
    ///
    /// One function because there are two callers and no way for the compiler
    /// to notice when only one of them learns a new field: the startup
    /// workspace and a named bookmark describe the same thing, and
    /// [`ui_state::NamedArrangement`] says so in as many words. Restoring them
    /// through two copies of the same eight lines is how a field comes to
    /// persist but never come back from a bookmark — a bug with no compile
    /// error behind it.
    ///
    /// The starred tools are the one thing it does not speak for: they live at
    /// the file's own level rather than inside an arrangement
    /// ([`ui_state::Workspace::favorite_tools`]), precisely so that opening a
    /// bookmark cannot rearrange the rail the trader curated.
    pub(super) fn restore_chrome(&mut self, chrome: &ui_state::SavedChrome) {
        *self.tz = TzOffset::new(chrome.timezone_minutes);
        let dock_tab = chrome.dock_tab.and_then(crate::dock::DockTab::from_saved);
        self.dock.restore(chrome.dock_visible, dock_tab);
        self.tabs.set_panel_folds(chrome.orderflow_folds.clone());
        self.toolrail
            .set_dock(quantick_ui_model::tool_rail::rail_dock(chrome.rail_dock));
        self.toolrail.set_visible(chrome.rail_visible);
        *self.show_perf = chrome.perf_readings;
        *self.record_deals = chrome.record_deals;
        self.history.restore_saved(
            chrome.progressive_history,
            chrome.history_reach_span_minutes,
            chrome.history_reach.as_deref(),
            chrome.venue_lead_in,
        );
        self.drawing_chrome
            .restore_inspector_position(chrome.inspector_position);
    }
    fn active_tab(&self) -> &Tab {
        &self.tabs[self.tabs.active_index()]
    }
    pub(super) fn active_tab_mut(&mut self) -> &mut Tab {
        self.tabs.runtime_mut(self.tabs.active_index())
    }
    /// Work out which remembered workspace files are still there.
    ///
    /// Called when the list changes, never from the menu body — see
    /// `WorkspaceFiles::recent_on_disk`. The stored list keeps every entry: a file on
    /// a drive that is merely unplugged today comes back when it is plugged
    /// in, and only the menu is filtered.
    pub(super) fn refresh_recent_workspaces(&mut self) {
        let existing =
            quantick_stores::bundle::existing_recent(self.workspace.files.session().recent());
        self.workspace.files.set_recent_on_disk(existing);
    }
}

impl quantick_control_handlers::market_palette::MarketTabs for ArrangementAdapter<'_> {
    fn focus_tab(&mut self, index: usize) {
        self.tabs.select(index);
        self.surface.show_market();
    }
    fn open_tab(&mut self, choice: &OpenChoice, bar: Option<BarConfiguration>) -> TabOpening {
        let shown = self.tabs.active_index();
        ArrangementAdapter::open_tab(self, choice.feed_id.clone(), choice.symbol.clone(), bar);
        let timeframes = super::saved_context_intervals(&choice.context_bars, None);
        self.active_tab_mut().canvas.open_context_on(&timeframes);
        let tab = self.tabs.active_id();
        self.workspace
            .files
            .book_mut()
            .sync_mut()
            .join(tab, choice.arrival());
        (choice.background).then(|| self.tabs.select(shown));
        Ok(tab)
    }
    fn set_flow_bar(&mut self, tab: u64, bar: BarConfiguration) -> Result<(), OwnerFault> {
        let tab =
            (self.tabs.by_id_mut(tab)).ok_or_else(|| OwnerFault::new("The tab has closed"))?;
        let set = tab.set_pane_bar_spec(0, bar);
        set.map(drop).map_err(|e| OwnerFault::new(e.to_string()))
    }
}
