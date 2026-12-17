//! Concrete workspace state and the native presentation adapter.
//!
//! The process keeps this payload while a view changes presentation. Existing
//! stores remain I/O adapters, including legacy installation-local fields.
use eframe::egui;
use quantick_shell_runtime::operator_home::operator_paths;
use quantick_ui_model::tab_layout::LayoutRead;
use quantick_workspace::lifetime::{
    LifetimeError, PresentationId, ResourceError, ViewId, WorkspaceId, WorkspaceLifetime,
    WorkspaceView,
};

pub(crate) struct WorkspaceRuntime {
    pub(super) alerts: quantick_shell_runtime::alerts_host::Runtime,
    pub(super) chart_theme: quantick_chart::style::ChartThemeSync,
    pub(super) appearance: quantick_stores::appearance::AppearanceStore,
    pub(super) lifetime: WorkspaceLifetime,
    pub(super) tabs: super::ArrangementHost,
    pub(super) indicators: quantick_ui_model::indicator_manager::IndicatorManager,
    pub(super) footprint_config: quantick_stores::footprint_config::FootprintConfig,
    pub(crate) style: crate::style::ChartStyle,
    pub(super) style_revision: u64,
    pub(super) history: quantick_session::HistorySettings,
    pub(super) tz: quantick_engine::civil::TzOffset,
    pub(super) workspace: quantick_shell_runtime::workspace_store::WorkspaceStore,
    /// Where orders go: the simulator or the one broker account.
    pub(super) broker: quantick_paper::route::BrokerSession,
    /// The trading lock every tab's account answers to, and its files.
    pub(super) lock: quantick_paper::trading_lock::store::HostedLock,
}

impl WorkspaceRuntime {
    pub(super) fn new(
        tab: crate::shell::Tab,
        trades_dir: std::path::PathBuf,
        reach_span_minutes: u32,
        config: &quantick_stores::config::AppConfig,
    ) -> Self {
        // Resolve each startup path once: the owned store writes where it loaded.
        let symbols_path = crate::store_home::path(quantick_stores::symbols_file::SYMBOLS_FILE);
        let footprint_settings_path =
            crate::store_home::path(quantick_stores::footprint_config::SETTINGS_FILE);
        let indicator_presets_path =
            crate::store_home::path(quantick_stores::indicator_presets::PRESETS_FILE);
        let layouts = super::layout_wiring::open_layout_store(config);
        Self {
            alerts: quantick_shell_runtime::alerts_host::Runtime::new(
                crate::store_home::path(quantick_stores::alerts::ALERTS_FILE),
                quantick_shell_runtime::metrics::wall_clock_ms(),
            ),
            chart_theme: Default::default(),
            appearance: quantick_stores::appearance::AppearanceStore::open(
                crate::store_home::path(quantick_stores::appearance::THEME_FILE),
            ),
            lifetime: WorkspaceLifetime::new(super::WORKSPACE_ID),
            tabs: super::ArrangementHost::new(
                super::WORKSPACE_ID,
                quantick_workspace::arrangement::TabId(super::FIRST_TAB_ID),
                tab,
            ),
            indicators: quantick_ui_model::indicator_manager::IndicatorManager::new(
                super::WORKSPACE_ID,
                quantick_stores::script_library::ScriptLibrary::open(
                    &quantick_stores::script_library::operator_dir(
                        operator_paths().indicators_dir.as_deref(),
                    ),
                ),
                &indicator_presets_path,
                quantick_shell_runtime::metrics::instant_now(),
            ),
            footprint_config: quantick_stores::footprint_config::load(
                &footprint_settings_path,
                &crate::store_home::footprint_preset(),
            ),
            style: crate::style::ChartStyle::default(),
            style_revision: 0,
            history: quantick_session::HistorySettings {
                progressive_history: true,
                history_reach: quantick_sources::history_reach::HistoryReach::default(),
                history_reach_span_minutes: reach_span_minutes,
                venue_lead_in: false,
            },
            tz: quantick_engine::civil::TzOffset::default(),
            workspace: quantick_shell_runtime::workspace_store::WorkspaceStore::new(
                quantick_stores::paths::ResolvedStorePaths {
                    symbols: symbols_path,
                    chart_layers: crate::store_home::path(quantick_layers::LAYERS_FILE),
                    footprint_settings: footprint_settings_path,
                    indicator_presets: indicator_presets_path,
                    ui_state: crate::store_home::path(quantick_stores::ui_state::UI_STATE_FILE),
                    bubble_assets: crate::store_home::path(
                        quantick_stores::bubble_assets::ASSETS_FILE,
                    ),
                },
                layouts,
                trades_dir,
                crate::store_home::open_book,
            ),
            broker: crate::paper_trading::account_route::session(config),
            lock: crate::paper_state::open_trading_lock(),
        }
    }

    /// Intake follows workspace ownership even while no native view can paint.
    pub(super) fn drain_tabs(&mut self, config: &quantick_stores::config::AppConfig) -> u64 {
        self.alerts.begin_frame();
        let active = self.tabs.active_id();
        let mut trades = 0_u64;
        let now = quantick_shell_runtime::metrics::wall_clock_ms();
        let (lock, date) = (
            &self.lock.handle,
            quantick_engine::civil::CivilDate::from_ms(now, self.tz),
        );
        lock.tell(now, date);
        for (tab_id, tab) in self.tabs.iter_with_ids_mut() {
            tab.paper.account_mut().set_trading_lock(lock.clone());
            let before = tab.link.live_trades;
            let policy = self.history.policy(self.tz, tab_id == active);
            // Told when its own drain begins, not at the tick's start: the
            // stamp its prints and depth take, and what its ages are judged at.
            tab.core.now.wall_ms = quantick_shell_runtime::metrics::wall_clock_ms();
            tab.tell_feed();
            tab.drain_frame_observed(tab_id, config, policy, &mut self.alerts);
            // The drain's end, read once: each live print it carried records
            // its drain time.
            tab.link
                .end_drain(quantick_shell_runtime::metrics::wall_clock_ms());
            trades += tab.link.live_trades - before;
        }
        self.alerts.end_frame();
        self.paper_settings().share_pending();
        self.route(config).frame();
        self.lock.save();
        trades
    }

    /// The route session, joined with the tabs it routes for.
    pub(super) fn route<'a>(
        &'a mut self,
        config: &'a quantick_stores::config::AppConfig,
    ) -> quantick_paper::route::RouteCall<'a> {
        let tabs = crate::paper_trading::account_route::RouteTabs(&mut self.tabs, config);
        quantick_paper::route::RouteCall::new(&mut self.broker, Box::new(tabs))
    }

    /// The paper settings' owner, over this workspace's tabs and store.
    pub(super) fn paper_settings(&mut self) -> super::paper_wiring::PaperSettingsAdapter<'_> {
        let (tabs, workspace) = (&mut self.tabs, &mut self.workspace);
        super::paper_wiring::PaperSettingsAdapter { tabs, workspace }
    }

    pub(crate) fn book(&self) -> &quantick_stores::workspaces::WorkspaceBookStore {
        self.workspace.files.book()
    }

    /// The open tabs in screen order, as the read families walk them.
    pub(crate) fn tabs(&self) -> &super::ArrangementHost {
        &self.tabs
    }

    /// The footprint setup a pane falls back to when it carries none.
    pub(crate) fn footprint_config(&self) -> &quantick_stores::footprint_config::FootprintConfig {
        &self.footprint_config
    }

    pub(crate) fn theme(&self) -> &quantick_appearance::ResolvedTheme {
        self.appearance.resolved()
    }

    pub(crate) fn layout_state(&self) -> LayoutRead<'_, crate::shell::EguiShell> {
        let (tabs, store) = (&self.tabs, self.workspace.files.layouts());
        LayoutRead { tabs, store }
    }

    /// Raise the export dialog, suggesting the active chart's name.
    pub(super) fn open_export(&mut self) {
        let tab = &self.tabs[self.tabs.active_index()];
        let (symbol, spec) = (&tab.core.symbol, tab.flow_pane.series.state.spec());
        quantick_shell_runtime::workspace_picker::open_export(
            self.workspace.picker_mut(),
            crate::store_home::home,
            symbol,
            spec,
        );
    }

    pub(super) fn id(&self) -> WorkspaceId {
        self.lifetime.id()
    }
    /// This workspace as `view` reaches it; a view that no longer resolves is
    /// a broken binding, so it panics rather than answering for another view.
    #[allow(clippy::expect_used, reason = "an unresolved view is a broken binding")]
    pub(super) fn bound(&self, view: &WorkspaceView) -> &Self {
        self.resolve(view).expect("bound workspace")
    }
    #[allow(clippy::expect_used, reason = "an unresolved view is a broken binding")]
    pub(super) fn bound_mut(&mut self, view: &WorkspaceView) -> &mut Self {
        self.resolve_mut(view).expect("bound workspace")
    }
    pub(super) fn widget_desk<'a>(
        &'a mut self,
        surfaces: &'a mut crate::widget_surfaces::WidgetSurfaces,
        config: &'a quantick_stores::config::AppConfig,
    ) -> crate::widget_surfaces::WidgetDesk<'a> {
        crate::widget_surfaces::WidgetDesk {
            surfaces,
            tabs: &mut self.tabs,
            reads: (config, self.tz),
        }
    }
    pub(super) fn active_tab(&self) -> &crate::shell::Tab {
        &self.tabs[self.tabs.active_index()]
    }
    pub(super) fn active_tab_mut(&mut self) -> &mut crate::shell::Tab {
        self.tabs.runtime_mut(self.tabs.active_index())
    }
    /// The slot a command from the chrome addresses: the active tab, its
    /// focused pane, that slot.
    pub(super) fn target_slot(
        &self,
        slot: quantick_chart::indicator_session::SlotId,
    ) -> super::TabSlot {
        let tab = self.active_tab();
        let (pane, side) = (tab.focused_pane().id, tab.focused_side());
        let (workspace, tab) = (self.id(), self.tabs.active_id());
        super::TabSlot {
            workspace,
            pane,
            tab,
            side,
            slot,
        }
    }
    pub(super) fn resolve(&self, view: &WorkspaceView) -> Result<&Self, LifetimeError> {
        self.lifetime.resolve(view)?;
        Ok(self)
    }
    pub(super) fn resolve_mut(&mut self, view: &WorkspaceView) -> Result<&mut Self, LifetimeError> {
        self.lifetime.resolve(view)?;
        Ok(self)
    }

    /// Resolve a captured owner/tab/pane/slot, independently of current focus.
    pub(super) fn validate_target(&self, target: super::TabSlot) -> Result<(), ResourceError> {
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

/// Native rendering identity stays outside the process-owned workspace payload.
pub(super) struct WindowPresentation {
    pub(super) context: Option<egui::Context>,
    pub(super) binding: WorkspaceView,
    pub(super) native: super::native_windows::NativeWindows,
}
impl WindowPresentation {
    /// The presentation of a fresh workspace's first view.
    #[allow(
        clippy::expect_used,
        reason = "a fresh workspace always binds its first view; there is no window to refuse at startup"
    )]
    pub(super) fn first(owner: &mut WorkspaceRuntime) -> Self {
        Self::new(owner).expect("a fresh workspace binds its first view")
    }
    pub(super) fn new(owner: &mut WorkspaceRuntime) -> Result<Self, LifetimeError> {
        let binding = owner.lifetime.bind_view(ViewId(0))?;
        let mut presentation = Self {
            binding,
            native: Default::default(),
            context: None,
        };
        presentation.rebind(owner, egui::ViewportId::ROOT)?;
        Ok(presentation)
    }
    /// Change native placement and the headless binding together, before paint.
    pub(super) fn rebind(
        &mut self,
        owner: &WorkspaceRuntime,
        destination: egui::ViewportId,
    ) -> Result<(), LifetimeError> {
        let source = self.binding.presentation();
        let destination_id = PresentationId(destination.0.value());
        let plan = owner
            .lifetime
            .plan_rebind(&self.binding, source, destination_id)?;
        owner.lifetime.rebind(&mut self.binding, plan)
    }
    pub(super) fn resolve<'a>(
        &self,
        owner: &'a WorkspaceRuntime,
        ctx: &egui::Context,
    ) -> Result<&'a WorkspaceRuntime, LifetimeError> {
        if self.binding.presentation() != Some(PresentationId(ctx.viewport_id().0.value())) {
            return Err(LifetimeError::ForeignView);
        }
        owner.resolve(&self.binding)
    }
}
