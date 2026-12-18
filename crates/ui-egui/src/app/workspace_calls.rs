//! The desk, Settings, REC, workspace book and the layout, paper and route
//! owners over the window fields they span, built by `QuantickApp::workspace_calls`
//! and lent to the control plane through `WorkspaceLender` and each family's blanket host.

use quantick_shell_runtime::metrics::instant_now;
use quantick_ui_model::layout_ops::LayoutPanes as _;

use eframe::egui;
use quantick_chart_interaction::pane::MenuIntent;
use quantick_control::{error::ControlError, wire::WireU64};
use quantick_control_handlers::annotate::AnnotateOwner;
use quantick_control_handlers::orderflow_settings::OrderflowSettingsOwner;
use quantick_control_handlers::pane_menu::{NO_OWNER, UNKNOWN_PANE};
use quantick_control_handlers::window_act::WindowOwner;
use quantick_control_handlers::workspace_book::{self as ops, WorkspaceOwner};
use quantick_control_handlers::{desk::DeskOwner, tab_index};
use quantick_control_wire::settings_sections::DeskAct;
use quantick_session::window_act::WindowAct;
use quantick_session::workspace_menu::WorkspaceCommand;
use quantick_ui_model::pane_menu_apply::{MenuWindow, apply_menu};
use quantick_workspace::book_upkeep;
use quantick_workspace::workspace_commit::DeskWrite;

use crate::toolrail::ToolRailExt as _;

use super::arrangement_adapter::ArrangementLender;
use super::layout_wiring::{LayoutAdapter, LayoutLender};
use super::workspace_runtime::{WindowPresentation, WorkspaceRuntime};

/// The surface-free owners over the window's workspace, lending its
/// arrangement chrome; their owner is `shell-runtime`.
pub(crate) type WorkspaceOwners<'a> = quantick_shell_runtime::workspace_owners::WorkspaceOwners<
    'a,
    crate::shell::EguiShell,
    ArrangementLender<'a>,
>;

/// The window's fields the workspace calls reach, borrowed apart.
pub(crate) struct WorkspaceCalls<'a> {
    pub(super) runtime: &'a mut WorkspaceRuntime,
    pub(super) presentation: &'a WindowPresentation,
    pub(super) chrome: &'a mut super::chrome::ChromeState,
    pub(super) pane_ids: &'a mut crate::canvas_layout::PaneIdAllocator,
    pub(super) config: &'a mut quantick_stores::config::AppConfig,
    pub(super) added_symbols: &'a mut quantick_stores::symbols_file::AddedSymbols,
    pub(super) control: &'a mut super::control_host::ControlState,
    pub(super) surfaces: &'a mut crate::surfaces::Surfaces,
    pub(super) health: &'a mut quantick_shell_runtime::health::HealthCounters,
    pub(super) drawings: &'a mut super::drawing_controller::DrawingController,
    pub(super) audio: &'a mut super::replay_and_history::AlertState,
}

/// The window's write lend, over the workspace it shows: each family that
/// writes is a blanket host over it, declared through `lent_host!` (lend.rs).
impl quantick_control_handlers::lend::WorkspaceLender for super::ControlWindow {
    type Calls<'a> = WorkspaceCalls<'a>;
    fn calls(&mut self) -> WorkspaceCalls<'_> {
        let mut calls = self.workspace_calls();
        calls.runtime = calls.runtime.bound_mut(&calls.presentation.binding);
        calls
    }
}

impl<'a> WorkspaceCalls<'a> {
    /// The same owners with the runtime bound to this window's view, as the
    /// launch phase and the harness hooks take them.
    pub(super) fn bound(mut self) -> Self {
        self.runtime = self.runtime.bound_mut(&self.presentation.binding);
        self
    }
    pub(super) fn into_wiring(self) -> super::indicator_wiring::IndicatorWiring<'a> {
        super::indicator_wiring::IndicatorWiring {
            runtime: self.runtime,
            surfaces: self.surfaces,
            #[cfg(any(feature = "scenario-harness", test))]
            harness: &mut self.chrome.harness,
        }
    }
    /// The indicator owners reborrowed, for a call that keeps the lent calls.
    pub(super) fn wiring(&mut self) -> super::indicator_wiring::IndicatorWiring<'_> {
        super::indicator_wiring::IndicatorWiring {
            runtime: &mut *self.runtime,
            surfaces: &mut *self.surfaces,
            #[cfg(any(feature = "scenario-harness", test))]
            harness: &mut self.chrome.harness,
        }
    }
    /// The chart-layer owner.
    pub(crate) fn layers(self) -> super::chart_layers_wiring::LayerWiring<'a> {
        let chart_settings = &mut self.surfaces.chart_settings.model_state;
        super::chart_layers_wiring::LayerWiring::of(self.runtime, chart_settings)
    }
    /// The owners that paint nothing, over the same workspace, bound.
    pub(crate) fn owners(self) -> WorkspaceOwners<'a> {
        WorkspaceOwners {
            runtime: self.runtime.bound_mut(&self.presentation.binding),
            config: self.config,
            presets: &self.drawings.presets,
            layers: crate::pane::registered_layers,
            pane_ids: self.pane_ids,
            show_perf: &mut self.health.show_perf,
            record_deals: &mut self.chrome.record_deals,
            strip: &mut self.chrome.title_bar.surface,
            replay: &self.surfaces.replay_browser.model_state,
            chrome: ArrangementLender {
                layout: LayoutLender {
                    drawing_chrome: &mut self.surfaces.drawing_chrome,
                    toast: &mut self.surfaces.toast,
                    dialogs: &mut self.surfaces.layout_dialogs,
                    indicator_settings: &mut self.surfaces.indicator_settings,
                },
                toolrail: &mut self.surfaces.toolrail,
                dock: &mut self.surfaces.dock,
                palette: &mut self.surfaces.market_palette,
                workspace_menu: &mut self.chrome.window_menu.tab_workspace,
                #[cfg(any(feature = "scenario-harness", test))]
                harness: &self.chrome.harness,
            },
        }
    }
    /// The same owners reborrowed, for a call that keeps the lent calls.
    pub(crate) fn owners_mut(&mut self) -> WorkspaceOwners<'_> {
        self.reborrow().owners()
    }
    /// The bank of saved drawing defaults and named presets.
    pub(crate) fn drawing_presets(self) -> &'a mut quantick_drawings::presets::PresetStore {
        &mut self.drawings.presets
    }
    /// The tabs-and-panes write view over the bound workspace: the tab or
    /// pane an action targets.
    pub(crate) fn tabs_mut(self) -> super::control_host::TabsMut<'a> {
        let runtime = self.runtime.bound_mut(&self.presentation.binding);
        let reach = &mut runtime.history.history_reach;
        super::control_host::TabsMut::new(&mut runtime.tabs, &*self.config, reach)
    }
    pub(crate) fn layout(&mut self) -> LayoutAdapter<'_> {
        let runtime = self.runtime.bound_mut(&self.presentation.binding);
        super::layout_adapter(runtime, self.surfaces)
    }

    fn layer_wiring(&mut self) -> super::chart_layers_wiring::LayerWiring<'_> {
        let settings = &mut self.surfaces.chart_settings.model_state;
        super::chart_layers_wiring::LayerWiring::of(self.runtime, settings)
    }

    fn require_pane(&self, tab: u64, pane: u64) -> Result<(), ControlError> {
        let tabs = &self.runtime.tabs;
        quantick_control_handlers::chart_settings::require_pane(tabs, tab, pane, |index, pane| {
            (tabs.get(index)).is_some_and(|tab| tab.panes().any(|(held, _)| held.id == pane))
        })
    }

    /// Run one desk write over the live window; `true` once it reached the disk.
    pub(super) fn commit_desk(&mut self, write: DeskWrite) -> bool {
        self.owners_mut().commit_desk(write)
    }

    /// What the frame owes the book, once its panes are built and seeded; with
    /// autosave on, the quiet edits are written through.
    pub(super) fn maintain(&mut self) {
        self.layout().ops().own_copies();
        let upkeep = book_upkeep::maintain(&mut self.owners_mut(), instant_now());
        self.runtime.workspace.files.book().save_upkeep(upkeep.save);
        let due = upkeep.write_through;
        if !due.is_empty() {
            self.as_hand(|calls, to| ops::write_through(&mut calls.owners_mut(), to, &due));
        }
    }

    /// Run `act` journaled as the trader's hand, toasting each note it answers.
    pub(super) fn as_hand<I: IntoIterator<Item = String>>(
        &mut self,
        act: impl FnOnce(&mut Self, ops::Journal<'_, super::control_host::ControlAccess>) -> I,
    ) {
        let mut access = self.control.control_access.take();
        let hand = access.as_mut().and_then(|access| access.hand_actor());
        let notes = act(self, access.as_mut().zip(hand.as_ref()));
        self.control.control_access = access;
        for message in notes {
            crate::surfaces::toast::note(&mut self.surfaces.toast, message, instant_now());
        }
    }

    /// Carry out what a workspace row or the toolbar asked for, on what the
    /// active tab shows now, journaled as the trader's hand.
    pub(super) fn apply_workspace_command(&mut self, command: WorkspaceCommand) {
        let tab = self.runtime.tabs.active_id();
        book_upkeep::watch_tab(&mut self.owners_mut(), tab, instant_now());
        let symbol = self.runtime.active_tab().core.symbol.clone();
        let mut menu = std::mem::take(&mut self.chrome.window_menu.tab_workspace);
        self.as_hand(|calls, to| {
            let owners = &mut calls.owners_mut();
            ops::apply_row_command(owners, to, &mut menu, tab, &symbol, command)
        });
        self.chrome.window_menu.tab_workspace = menu;
    }
}

/// `appearance.apply` stores the theme and publishes it to every painter.
impl quantick_control_handlers::appearance::AppearancePort for WorkspaceCalls<'_> {
    fn appearance_store(&self) -> &quantick_stores::appearance::AppearanceStore {
        &self.runtime.appearance
    }
    fn appearance_store_mut(&mut self) -> &mut quantick_stores::appearance::AppearanceStore {
        &mut self.runtime.appearance
    }
    fn publish_appearance(&mut self) {
        super::frame::sync_appearance(
            self.presentation.context.as_ref(),
            self.runtime,
            &mut self.drawings.presets,
        );
    }
}

/// `settings.open` and the `desk.*` calls land on the same acts as the `⋮` rows.
impl DeskOwner for WorkspaceCalls<'_> {
    fn act(&mut self, act: DeskAct) -> bool {
        match act {
            DeskAct::OpenSettings(section) => {
                let menu = &mut self.chrome.window_menu;
                let viewport = menu.windows_viewport.unwrap_or(egui::ViewportId::ROOT);
                let settings = &mut self.surfaces.settings_window;
                super::chrome::settings::open(menu, settings, viewport, section);
                true
            }
            DeskAct::Save(reason) => self.commit_desk(DeskWrite::Save(reason)),
            DeskAct::Forget => self.commit_desk(DeskWrite::ForgetSavedDesk),
            DeskAct::PickExport => {
                let free = !self.runtime.workspace.picker_mut().is_open();
                self.runtime.open_export();
                free
            }
            DeskAct::PickImport => {
                let picker = self.runtime.workspace.picker_mut();
                let free = !picker.is_open();
                quantick_shell_runtime::workspace_picker::open_import(
                    picker,
                    crate::store_home::home,
                );
                free
            }
            DeskAct::ReadReopen => self.runtime.workspace.files.session().save_on_exit(),
            DeskAct::SetReopen(reopen) => self.commit_desk(DeskWrite::SetReopen(reopen)),
        }
    }
}

/// The menu's surface acts: each lands on the owner the row's click reached.
impl WindowOwner for WorkspaceCalls<'_> {
    fn act(&mut self, act: WindowAct) -> bool {
        match act {
            WindowAct::ToggleDock => self.surfaces.dock.toggle_visible(),
            WindowAct::OpenDockTab(tab) => self.surfaces.dock.open_tab(tab),
            WindowAct::SetToolboxDock(dock) => self.surfaces.toolrail.set_dock(dock),
            WindowAct::ToggleToolbox => self.surfaces.toolrail.toggle_visible(),
            WindowAct::Open(id) => return self.chrome.windows.insert(id),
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
            WindowAct::OpenIndicatorSettings(slot) => return self.wiring().open_settings(slot),
            WindowAct::ResetStartupDesk => return self.commit_desk(DeskWrite::Forget),
            WindowAct::OpenRecentDesk(path) => self.bundle_adapter().import_workspace_from(&path),
            WindowAct::RevealDesk => self.bundle_adapter().reveal_cockpit_home(),
        }
        true
    }
}

impl quantick_ui_model::frame_settlement::Host for WorkspaceCalls<'_> {
    fn switch_market(&mut self) -> bool {
        let tab = self.runtime.active_tab_mut();
        tab.maybe_switch_feed(self.config).selection_changed()
    }
    fn apply_spec(&mut self) {
        self.runtime
            .bound_mut(&self.presentation.binding)
            .active_tab_mut()
            .apply_spec_changes();
    }
    fn follow_market(&mut self) {
        self.layout().follow_market_changes(instant_now());
    }
    fn open_tabs(&self) -> usize {
        self.runtime.tabs.len()
    }
    fn pending_layout(&mut self, index: usize) {
        let id = self.runtime.tabs.id_at(index);
        let tab = self.runtime.tabs.runtime_mut(index);
        tab.apply_pending_layout(id, self.config, &self.runtime.style, self.pane_ids);
    }
    fn maintain_layouts(&mut self) {
        self.layout().maintain_layouts();
    }
    fn maintain_workspaces(&mut self) {
        self.maintain();
    }
}

impl<'a> From<WorkspaceCalls<'a>> for Box<dyn WorkspaceOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.owners())
    }
}

impl<'a> From<WorkspaceCalls<'a>> for Box<dyn AnnotateOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.owners())
    }
}

impl<'a> From<WorkspaceCalls<'a>> for Box<dyn OrderflowSettingsOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.owners())
    }
}

impl<'a> From<WorkspaceCalls<'a>> for &'a mut dyn quantick_drawings::PresetHost {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        calls.drawing_presets()
    }
}

impl quantick_control_wire::drawing_magnet::RailMagnetPort for WorkspaceCalls<'_> {
    fn switch_rail_magnet(&mut self, on: bool) -> bool {
        self.surfaces.toolrail.model_state.switch_rail_magnet(on)
    }
}

/// The chart look's calls: the settings window, the layer switches and the
/// panes' menu rows, on the tabs the workspace holds.
impl quantick_control_handlers::chart_settings::ChartStyleOwner for WorkspaceCalls<'_> {
    fn drawing_autosave(
        &mut self,
        tab: u64,
        pane: u64,
        on: Option<bool>,
    ) -> Result<(bool, bool), ControlError> {
        self.require_pane(tab, pane)?;
        (self.layout().drawing_autosave(tab, pane, on)).map_err(|error| {
            quantick_control_handlers::drawing_autosave::unavailable(error.to_string())
        })
    }
    fn apply_chart_settings(
        &mut self,
        input: quantick_control_wire::chart_settings::ChartSettingsInput,
    ) -> Result<
        quantick_control_wire::chart_settings::ChartSettingsResult,
        quantick_stores::candle_presets::PresetError,
    > {
        self.layer_wiring().chart_settings(input)
    }
    fn switch_chart_layer(&mut self, tab_id: u64, pane_id: u64, layer_id: &str, visible: bool) {
        let Some(index) = self.runtime.tabs.position(tab_id) else {
            return;
        };
        let tab = self.runtime.tabs.get(index);
        let found = tab.and_then(|tab| tab.panes().find(|(pane, _)| pane.id == pane_id));
        let layer =
            found.and_then(|(pane, side)| Some((side, pane.layers.registry().resolve(layer_id)?)));
        if let Some((side, layer)) = layer {
            self.layer_wiring().set_visible(index, side, layer, visible);
        }
    }
    fn invoke_pane_menu(
        &mut self,
        tab: u64,
        pane: u64,
        choice: MenuIntent,
    ) -> Result<(), ControlError> {
        let index = tab_index(&self.runtime.tabs, Some(WireU64::new(tab)))?;
        let (runtime, presets) = (&mut *self.runtime, &self.drawings.presets);
        let tab = runtime.tabs.runtime_mut(index);
        let mut panes = std::iter::once(&mut tab.flow_pane).chain(&mut tab.time_panes);
        let refuse = ControlError::invalid_request;
        let pane = panes
            .find(|held| held.id == pane)
            .ok_or_else(|| refuse(UNKNOWN_PANE))?;
        let settings = runtime.workspace.files.canvas_settings();
        let seat = (&mut tab.core.market.strategies, &mut *tab.paper);
        let window = MenuWindow::new(settings, seat, presets, false, instant_now());
        let missed = apply_menu(pane.menu_write(), window, choice).missed;
        self.layer_wiring().apply_actions(Some(index));
        (!missed).then_some(()).ok_or_else(|| refuse(NO_OWNER))
    }
}

impl<'a> quantick_control_handlers::market_tab::MarketTabOwner<'a> for WorkspaceCalls<'a> {
    fn lend_tab(self, index: usize) -> Option<quantick_control_handlers::market_tab::LentTab<'a>> {
        self.tabs_mut().lend_tab(index)
    }
    fn carry_market_drawings(&mut self, feed_id: &str, from: &str, to: &str) -> usize {
        self.layout().carry_market_drawings(feed_id, from, to)
    }
}

impl quantick_control_handlers::market_palette::MarketPaletteOwner for WorkspaceCalls<'_> {
    fn listed_markets(&self) -> quantick_stores::market_list::MarketSnapshot {
        let lists = (&*self.config, &*self.added_symbols);
        let recent = &self.surfaces.market_palette.model_state.recent;
        let book = self.runtime.workspace.files.book();
        quantick_ui_model::tab_record::market_snapshot(&self.runtime.tabs, lists, book, recent)
    }
    fn market_tabs(
        &mut self,
    ) -> Box<dyn quantick_control_handlers::market_palette::MarketTabs + '_> {
        Box::new(self)
    }
    fn market_catalog(&mut self) -> quantick_stores::symbol_catalog::SymbolCatalog<'_> {
        quantick_stores::symbol_catalog::SymbolCatalog {
            config: &mut *self.config,
            added: &mut *self.added_symbols,
            path: self.runtime.workspace.files.symbols_path(),
        }
    }
    fn show_market_palette(
        &mut self,
        query: &str,
        target: Option<quantick_stores::market_list::SwitchTarget>,
    ) {
        let intent = quantick_ui_model::market_palette::Intent::open(query, target);
        self.surfaces.market_palette.update(intent);
    }
}
