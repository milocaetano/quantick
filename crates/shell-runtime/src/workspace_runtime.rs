//! The process-owned workspace: every tab and the stores above them, held
//! while a native view changes presentation.
//!
//! The window keeps its native half (the egui context, the view binding, the
//! native windows) beside this and injects the homes it resolved; nothing here
//! reads an environment variable or names a test scratch folder. The window
//! drains the tabs once per frame through [`WorkspaceRuntime::drain_tabs`].

use std::borrow::BorrowMut;
use std::path::{Path, PathBuf};

use quantick_chart::indicator_registry::TabSlot;
use quantick_chart::indicator_session::SlotId;
use quantick_control_handlers::script_strategy::DEFAULT_LIBRARY;
use quantick_paper::PaperAccount;
use quantick_paper::route::{BrokerSession, RouteCall, Staged};
use quantick_paper::trading_lock::AssetMove;
use quantick_paper::trading_lock::store::HostedLock;
use quantick_paper::trading_lock::{DayRead, DayRetry};
use quantick_session::lock_watch::LockWatch;
use quantick_session::lock_watch::saved::WatchedLocks;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_sources::config::VenueGrant;
use quantick_stores::config::AppConfig;
use quantick_stores::footprint_config::FootprintConfig;
use quantick_stores::paths::ResolvedStorePaths;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_ui_model::discipline::LockWindow;
use quantick_ui_model::indicator_manager::IndicatorManager;
use quantick_ui_model::tab_layout::LayoutRead;
use quantick_workspace::arrangement::{Arrangement, TabId};
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::lifetime::{
    LifetimeError, ResourceError, WorkspaceId, WorkspaceLifetime, WorkspaceView,
};

use crate::latest_read::{LatestRead, Read};
use crate::metrics::{instant_now, wall_clock_ms};
use crate::workspace_bundle::CockpitHome;
use crate::workspace_store::WorkspaceStore;

mod calls;
mod reads;
mod route;

pub use route::{ExitStep, PaperSettingsAdapter, PluginRoute, RouteTabs, broker_session};

/// The one workspace the window holds.
pub const WORKSPACE_ID: WorkspaceId = WorkspaceId(0);
/// Id of the tab the window opens with.
pub const FIRST_TAB_ID: u64 = 0;

/// What a capture staged for the account route, from the active chart's mark
/// and the config; the shipped shell stages nothing.
pub type RouteStage = fn(Option<rust_decimal::Decimal>, &AppConfig) -> Option<Staged>;

/// Everything above a tab that is not painting.
pub struct WorkspaceRuntime<S: TabShell> {
    pub alerts: crate::alerts_host::Runtime,
    pub chart_theme: quantick_chart::style::ChartThemeSync,
    pub appearance: quantick_stores::appearance::AppearanceStore,
    pub lifetime: WorkspaceLifetime,
    pub tabs: Arrangement<Tab<S>>,
    pub hidden: crate::hidden_tabs::HiddenTabs,
    pub indicators: IndicatorManager,
    pub footprint_config: FootprintConfig,
    pub style: quantick_chart::style::ChartStyle,
    pub style_revision: u64,
    pub history: quantick_session::HistorySettings,
    /// The Settings switches the window owns. The history two are read from
    /// `history`, never here: `shown_switches` answers for all of them.
    pub switches: quantick_control_wire::settings_sections::SwitchValues,
    pub tz: quantick_engine::civil::TzOffset,
    pub workspace: WorkspaceStore,
    /// Where orders go: the simulator or the one broker account.
    pub broker: BrokerSession,
    /// The venue in use, which `broker` was built for.
    chosen: Option<VenueGrant>,
    pub plugin_route: PluginRoute,
    /// The trading lock every tab's account answers to, and its files; a tab
    /// playing a recording keeps that one's day apart from it.
    pub lock: HostedLock,
    /// Its saved day read again, while it does not read.
    pub lock_day: LatestRead<DayRetry>,
    /// The lock scripts asked about each order, before it goes or after it went,
    /// their answers and the files that keep them.
    pub watched_locks: WatchedLocks,
    /// The panel a plugin draws in the drawer.
    pub plugin_panel: crate::plugin_panel::PluginPanel,
    /// The Discipline window's draft and the rules banner's last refusal.
    pub lock_window: LockWindow,
    /// What a capture staged for the route.
    pub stage: RouteStage,
    /// Where this run's cockpit lives.
    pub home: CockpitHome,
}

impl Read for DayRetry {
    type Found = DayRead;

    fn run(&self) -> DayRead {
        self.read()
    }
}

impl<S: TabShell> WorkspaceRuntime<S> {
    /// Open the workspace on `tab`, its stores under `home` and its book by
    /// `open_book`, its trading lock `lock`, and the route the config names.
    pub fn new(
        tab: Tab<S>,
        (home, open_book): (CockpitHome, fn(&Path) -> WorkspaceBookStore),
        layouts: LayoutStore,
        (trades_dir, reach_span_minutes): (PathBuf, u32),
        lock: HostedLock,
        config: &AppConfig,
    ) -> Self {
        use quantick_stores::{alerts, appearance, footprint_config as footprint};
        let path = home.path;
        let stores = ResolvedStorePaths {
            symbols: path(quantick_stores::symbols_file::SYMBOLS_FILE),
            chart_layers: path(quantick_layers::LAYERS_FILE),
            footprint_settings: path(footprint::SETTINGS_FILE),
            indicator_presets: path(quantick_stores::indicator_presets::PRESETS_FILE),
            ui_state: path(quantick_stores::ui_state::UI_STATE_FILE),
            bubble_assets: path(quantick_stores::bubble_assets::ASSETS_FILE),
        };
        let library = crate::paper_home::indicators_dir();
        let strategies = &crate::operator_home::operator_paths().strategies_dir;
        let chosen = config.broker.launch_venue();
        Self {
            alerts: crate::alerts_host::Runtime::new(path(alerts::ALERTS_FILE), wall_clock_ms()),
            chart_theme: Default::default(),
            appearance: appearance::AppearanceStore::open(path(appearance::THEME_FILE)),
            lifetime: WorkspaceLifetime::new(WORKSPACE_ID),
            tabs: Arrangement::new(WORKSPACE_ID, TabId(FIRST_TAB_ID), tab),
            hidden: Default::default(),
            indicators: IndicatorManager::new(
                WORKSPACE_ID,
                quantick_stores::script_library::ScriptLibrary::open(&library)
                    .beside(strategies.as_deref().unwrap_or(DEFAULT_LIBRARY)),
                &stores.indicator_presets,
                instant_now(),
            ),
            footprint_config: footprint::load(
                &stores.footprint_settings,
                &(home.footprint_preset)(),
            ),
            style: quantick_chart::style::ChartStyle::default(),
            style_revision: 0,
            history: quantick_session::HistorySettings {
                progressive_history: true,
                history_reach: Default::default(),
                history_reach_span_minutes: reach_span_minutes,
                venue_lead_in: false,
            },
            switches: Default::default(),
            tz: quantick_engine::civil::TzOffset::default(),
            workspace: WorkspaceStore::new(
                stores,
                layouts,
                trades_dir,
                path(quantick_paper::state::STATE_FILE),
                open_book,
            ),
            broker: broker_session(config, chosen.as_ref(), path),
            chosen,
            plugin_route: PluginRoute::default(),
            lock,
            lock_day: LatestRead::default(),
            watched_locks: WatchedLocks::new(
                LockWatch::new(crate::scripts::lock_script_runtime(), instant_now),
                crate::scripts::lock_hint_runtime(),
            ),
            plugin_panel: crate::plugin_panel::PluginPanel {
                library: strategies.as_deref(),
                ..Default::default()
            },
            lock_window: LockWindow::default(),
            stage: |_, _| Some((None, None)),
            home,
        }
    }

    /// Intake follows workspace ownership even while no native view can paint.
    pub fn drain_tabs(&mut self, config: &AppConfig) -> u64 {
        self.alerts.begin_frame();
        let active = self.tabs.active_id();
        let mut trades = 0_u64;
        let now = wall_clock_ms();
        let (lock, date) = (
            &self.lock.handle,
            quantick_engine::civil::CivilDate::from_ms(now, self.tz),
        );
        lock.tell(
            now,
            date,
            quantick_paper::trading_lock::ClockTime::from_ms(now, self.tz),
        );
        if let Some(read) = self.lock.day_to_read()
            && self.lock_day.wanted().is_none()
        {
            self.lock_day.ask(read);
        }
        if let Some(found) = self.lock_day.poll() {
            self.lock.join_day(found);
        }
        let moved = config.assets_moved().into_iter();
        lock.tell_moves(moved.map(|(name, to)| (name, AssetMove::from(to))));
        let counting = self.watched_locks.counting();
        counting.follow_live(&self.lock.handle, now, self.tz);
        for (tab_id, tab) in self.tabs.iter_with_ids_mut() {
            let (venue, symbol) = quantick_ui_model::tab_layout::market_of(tab);
            let asset = config.market_asset(venue, symbol);
            let account = BorrowMut::<PaperAccount>::borrow_mut(tab.paper.account_mut());
            account.set_lock_zone(self.tz);
            account.set_trading_lock(lock.clone());
            account.set_lock_asset(&asset);
            self.watched_locks.trades(&asset);
            account.record_lock_questions(self.watched_locks.watch.watching());
            tab.paper.count_with(self.watched_locks.counting());
            let before = tab.link.live_trades;
            let policy = self.history.policy(self.tz, tab_id == active);
            // Told when its own drain begins, not at the tick's start: the
            // stamp its prints and depth take, and what its ages are judged at.
            let now_ms = wall_clock_ms();
            tab.core.now.wall_ms = now_ms;
            tab.paper.tell_broker_time(now_ms);
            tab.tell_feed();
            tab.drain_frame_observed(tab_id, config, policy, &mut self.alerts);
            // The drain's end, read once: each live print it carried records
            // its drain time.
            tab.link.end_drain(wall_clock_ms());
            if tab_id == active {
                tab.paper.ask_standing();
            }
            self.watched_locks.watch.hear(&mut tab.core.lock_asks);
            trades += tab.link.live_trades - before;
        }
        self.watched_locks.tick(now);
        self.hidden.prepare(&mut self.tabs, now);
        self.alerts.end_frame();
        self.paper_settings().share_pending();
        self.route(config).frame();
        self.follow_switch(config);
        self.lock.save();
        trades
    }

    /// Write down what the app must find again, as it closes.
    pub fn save_at_exit(&mut self) {
        self.lock.save_at_exit();
        self.watched_locks.keep_decided();
    }

    /// The route session, joined with the tabs it routes for.
    pub fn route<'a>(&'a mut self, config: &'a AppConfig) -> RouteCall<'a> {
        let active = &self.tabs[self.tabs.active_index()];
        let chosen = self.chosen.as_ref();
        let plugin_allows = self.plugin_route.judge(config, chosen, active);
        let tabs = RouteTabs {
            plugin_allows,
            broker_enabled: chosen.is_some(),
            tabs: &mut self.tabs,
            config,
            stage: self.stage,
        };
        RouteCall::new(&mut self.broker, Box::new(tabs))
    }

    /// The paper settings' owner, over this workspace's tabs and store.
    pub fn paper_settings(&mut self) -> PaperSettingsAdapter<'_, S> {
        let (tabs, workspace) = (&mut self.tabs, &mut self.workspace);
        PaperSettingsAdapter { tabs, workspace }
    }

    #[must_use]
    pub fn book(&self) -> &WorkspaceBookStore {
        self.workspace.files.book()
    }

    /// The open tabs in screen order, as the read families walk them.
    #[must_use]
    pub fn tabs(&self) -> &Arrangement<Tab<S>> {
        &self.tabs
    }

    /// The footprint setup a pane falls back to when it carries none.
    #[must_use]
    pub fn footprint_config(&self) -> &FootprintConfig {
        &self.footprint_config
    }

    #[must_use]
    pub fn theme(&self) -> &quantick_appearance::ResolvedTheme {
        self.appearance.resolved()
    }

    #[must_use]
    pub fn layout_state(&self) -> LayoutRead<'_, S> {
        let (tabs, store) = (&self.tabs, self.workspace.files.layouts());
        LayoutRead { tabs, store }
    }

    /// Raise the export dialog at the cockpit home, suggesting the active
    /// chart's name.
    pub fn open_export(&mut self) {
        let tab = &self.tabs[self.tabs.active_index()];
        let (symbol, spec) = (&tab.core.symbol, tab.flow_pane.series.state.spec());
        let (picker, home) = (self.workspace.picker_mut(), self.home.home);
        crate::workspace_picker::open_export(picker, home, symbol, spec);
    }

    #[must_use]
    pub fn id(&self) -> WorkspaceId {
        self.lifetime.id()
    }
    /// This workspace as `view` reaches it; a view that no longer resolves is
    /// a broken binding, so it panics rather than answering for another view.
    #[allow(clippy::expect_used, reason = "an unresolved view is a broken binding")]
    #[must_use]
    pub fn bound(&self, view: &WorkspaceView) -> &Self {
        self.resolve(view).expect("bound workspace")
    }
    #[allow(clippy::expect_used, reason = "an unresolved view is a broken binding")]
    pub fn bound_mut(&mut self, view: &WorkspaceView) -> &mut Self {
        self.resolve_mut(view).expect("bound workspace")
    }
    #[must_use]
    pub fn active_tab(&self) -> &Tab<S> {
        &self.tabs[self.tabs.active_index()]
    }
    pub fn active_tab_mut(&mut self) -> &mut Tab<S> {
        self.tabs.runtime_mut(self.tabs.active_index())
    }
    /// The slot a command from the chrome addresses: the active tab, its
    /// focused pane, that slot.
    #[must_use]
    pub fn target_slot(&self, slot: SlotId) -> TabSlot {
        let tab = self.active_tab();
        let (pane, side) = (tab.focused_pane().id, tab.focused_side());
        let (workspace, tab) = (self.id(), self.tabs.active_id());
        TabSlot {
            workspace,
            pane,
            tab,
            side,
            slot,
        }
    }
    pub fn resolve(&self, view: &WorkspaceView) -> Result<&Self, LifetimeError> {
        self.lifetime.resolve(view)?;
        Ok(self)
    }
    pub fn resolve_mut(&mut self, view: &WorkspaceView) -> Result<&mut Self, LifetimeError> {
        self.lifetime.resolve(view)?;
        Ok(self)
    }

    /// Resolve a captured owner/tab/pane/slot, independently of current focus.
    pub fn validate_target(&self, target: TabSlot) -> Result<(), ResourceError> {
        let address = target.address();
        self.lifetime.validate_address(address)?;
        let tab = self
            .tabs
            .by_id(address.tab)
            .ok_or(ResourceError::MissingTab)?;
        let pane = tab
            .pane_at(target.side.index())
            .filter(|pane| pane.id == address.pane)
            .ok_or(ResourceError::MissingPane)?;
        if !self.indicators.registry.contains(target)
            && !pane
                .indicators
                .all()
                .iter()
                .any(|view| view.slot.0 == address.slot)
        {
            return Err(ResourceError::MissingSlot);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "workspace_runtime_tests.rs"]
mod tests;
