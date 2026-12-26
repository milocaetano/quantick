//! The window's side of the arrangement adapter
//! ([`quantick_shell_runtime::arrangement_adapter`]): the surfaces it lends as
//! the adapter's [`ArrangementChrome`] and the owners' [`TradingChrome`],
//! [`ThemeChrome`] and [`WindowChrome`], and the feed a new
//! tab opens on — spawned here, where the feed host lives, and adopted there.
use super::layout_wiring::LayoutLender;
use crate::pane::PaneSide;
use crate::shell::{EguiShell, Tab};
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::surfaces::settings_window::View as SettingsView;
use crate::toolrail::ToolRailExt as _;
use eframe::egui;
use quantick_chart::indicator_registry::TabSlot;
use quantick_control::error::ControlError;
use quantick_control_handlers::widgets::WidgetError;
use quantick_control_wire::drawing_magnet::RailMagnetPort as _;
use quantick_control_wire::notify::AgentPopup;
use quantick_control_wire::settings_sections::SettingsSection;
use quantick_control_wire::strategy_describe::{Command, Status};
use quantick_control_wire::widget::WidgetRead;
use quantick_engine::civil::TzOffset;
use quantick_feed::FeedHandle;
use quantick_session::workspace_menu::WorkspaceMenuState;
use quantick_shell_runtime::arrangement_adapter::{ArrangementChrome, ChromeCapture};
use quantick_shell_runtime::layout_adapter::LayoutChrome;
use quantick_shell_runtime::workspace_owners::{ThemeChrome, TradingChrome, WindowChrome};
use quantick_stores::config::{AppConfig, ProviderKind};
use quantick_ui_model::indicator_settings::Intent as IndicatorIntent;
use quantick_ui_model::layout_dialogs::{Effects, Intent};
use quantick_ui_model::market_palette::Intent as PaletteIntent;
use quantick_ui_model::settings_window::Model as SettingsModel;
use quantick_ui_model::tool_rail::ToolboxDock;
use quantick_workspace::canvas::CanvasRect;
use quantick_workspace::dock::DockTab;
use quantick_workspace::market_list::RecentMarkets;
use std::time::Instant;

/// The surface-free owners over the window's workspace, lending its
/// arrangement chrome; their owner is `shell-runtime`.
pub(crate) type WorkspaceOwners<'a> =
    quantick_shell_runtime::workspace_owners::WorkspaceOwners<'a, EguiShell, ArrangementLender<'a>>;

/// The arrangement adapter over the window's tabs, lending its surfaces.
pub(crate) type ArrangementAdapter<'a> =
    quantick_shell_runtime::arrangement_adapter::ArrangementAdapter<
        'a,
        EguiShell,
        ArrangementLender<'a>,
    >;

/// The workspace file owner over the window's tabs, lending the same surfaces.
pub(crate) type WorkspaceBundleAdapter<'a> =
    quantick_shell_runtime::workspace_bundle::WorkspaceBundleAdapter<
        'a,
        EguiShell,
        ArrangementLender<'a>,
    >;

/// The painted surfaces a tab or chrome gesture reaches, borrowed for one adapter.
pub(crate) struct ArrangementLender<'a> {
    pub(super) layout: LayoutLender<'a>,
    pub(super) toolrail: &'a mut crate::toolrail::ToolRail,
    pub(super) dock: &'a mut crate::surfaces::dock::DockSurface,
    pub(super) palette: &'a mut crate::surfaces::MarketPaletteSurface,
    pub(super) window_menu: &'a mut super::menu_bar::WindowMenuState,
    pub(super) windows: &'a mut std::collections::BTreeSet<&'static str>,
    pub(super) widgets: &'a mut crate::widget_surfaces::WidgetSurfaces,
    pub(super) settings: &'a mut crate::surfaces::Adapter<SettingsModel, SettingsView>,
    pub(super) alerts: &'a mut crate::surfaces::alerts::AlertSurface,
    pub(super) popup: &'a mut super::alerts_runtime::Popup,
    pub(super) describe: &'a mut super::strategy_describe_wiring::DescribeSurface,
    pub(super) audio: &'a mut super::replay_and_history::AlertState,
    pub(super) seat: &'a mut Option<super::control_host::ControlAccess>,
    pub(super) context: Option<&'a eframe::egui::Context>,
    #[cfg(any(feature = "harness", test))]
    pub(super) harness: &'a crate::harness::Harness,
}

impl LayoutChrome<EguiShell> for ArrangementLender<'_> {
    fn note(&mut self, message: String, now: Instant) {
        self.layout.note(message, now);
    }
    fn context_pane_moved(&mut self, tab: u64, from: usize, to: usize) {
        self.layout.context_pane_moved(tab, from, to);
    }
    fn leave_inline_edit(&mut self, tabs: &mut super::ArrangementHost, tab: u64, side: PaneSide) {
        self.layout.leave_inline_edit(tabs, tab, side);
    }
    fn layout_dialog(&mut self, intent: Intent) -> Effects {
        self.layout.layout_dialog(intent)
    }
}

impl quantick_shell_runtime::workspace_owners::HandChrome for ArrangementLender<'_> {
    type Window = super::ControlWindow;
    fn hand_seat(&mut self) -> &mut Option<super::control_host::ControlAccess> {
        self.seat
    }
}

impl ArrangementChrome<EguiShell> for ArrangementLender<'_> {
    fn restore_dock(&mut self, visible: bool, tab: Option<DockTab>) {
        self.dock.restore(visible, tab);
    }
    fn set_rail(&mut self, dock: ToolboxDock, visible: bool) {
        self.toolrail.set_dock(dock);
        self.toolrail.set_visible(visible);
    }
    fn set_favorites(&mut self, tools: &[String]) -> Vec<String> {
        self.toolrail.set_favorites(tools)
    }
    fn restore_inspector(&mut self, position: Option<[f32; 2]>) {
        (self.layout.drawing_chrome)
            .edit()
            .restore_inspector_position(position);
    }
    fn flow_band_drawn(&self, tab: &Tab) -> bool {
        crate::orderflow_panel::flow_pane_shown(tab)
    }
    fn capture(&self) -> ChromeCapture<'_> {
        ChromeCapture {
            toolrail: &self.toolrail.model_state,
            dock: &self.dock.model_state,
            inspector: &self.layout.drawing_chrome.model_state.inspector,
        }
    }
    fn settle_strip(&mut self, closed: Option<Tab>, tz: TzOffset) {
        super::menu_bar::settle_strip(self.palette, tz, closed);
    }
    fn workspace_menu(&mut self) -> &mut WorkspaceMenuState {
        &mut self.window_menu.tab_workspace
    }
    #[cfg(any(feature = "harness", test))]
    fn harness_footprint(&self) -> bool {
        self.harness.footprint()
    }
    #[cfg(any(feature = "harness", test))]
    fn harness_candle_width(&self) -> Option<f32> {
        self.harness.candle_width()
    }
}

impl TradingChrome<EguiShell> for ArrangementLender<'_> {
    fn centre_flow_on_trade(&mut self, tab: &mut Tab, opened: i64, closed: i64) {
        super::frame::panels::center_flow_on_trade(tab, opened, closed, false);
    }
}

impl WindowChrome<EguiShell> for ArrangementLender<'_> {
    fn open_settings(&mut self, section: SettingsSection) {
        let viewport = (self.window_menu.windows_viewport).unwrap_or(egui::ViewportId::ROOT);
        super::chrome::settings::open(self.window_menu, self.settings, viewport, section);
    }
    fn toggle_dock(&mut self) {
        self.dock.toggle_visible();
    }
    fn open_dock_tab(&mut self, tab: DockTab) {
        self.dock.open_tab(tab);
    }
    fn set_rail_dock(&mut self, dock: ToolboxDock) {
        self.toolrail.set_dock(dock);
    }
    fn toggle_rail(&mut self) {
        self.toolrail.toggle_visible();
    }
    fn open_window(&mut self, id: &'static str) -> bool {
        self.windows.insert(id)
    }
    fn indicator_settings(&mut self, intent: Option<IndicatorIntent>) -> Option<TabSlot> {
        let settings = &mut *self.layout.indicator_settings;
        if let Some(intent) = intent {
            settings.update(intent);
        }
        settings.model_state.target()
    }
    fn indicator_settings_open(&self) -> bool {
        let settings = &self.layout.indicator_settings.model_state;
        settings.dialog().is_some()
    }
    fn recent_markets(&self) -> &RecentMarkets {
        &self.palette.model_state.recent
    }
    fn show_palette(&mut self, intent: PaletteIntent) {
        self.palette.update(intent);
    }
    fn open_window_menu(&mut self) -> bool {
        self.window_menu.open_from_toolbar()
    }
    fn float_origin(&self, tab: &Tab) -> (f32, f32) {
        tab.ui.floats.origin
    }
    fn float_monitor(&self, tab: &Tab, rect: CanvasRect) -> Option<String> {
        crate::floating_panes::monitor_of(rect, tab.ui.floats.scale)
    }
    fn widget(
        &mut self,
        tabs: &mut super::ArrangementHost,
        reads: (&AppConfig, TzOffset),
        id: &str,
        open: Option<bool>,
    ) -> Result<WidgetRead, WidgetError> {
        self.widgets.widget(tabs, reads, id, open)
    }
    fn switch_rail_magnet(&mut self, on: bool) -> bool {
        self.toolrail.model_state.switch_rail_magnet(on)
    }
    fn open_alerts(&mut self) {
        // What `requests::apply` does with an opening request.
        self.dock.reveal_collapsed();
        let opening = Box::new(crate::surfaces::alerts::Request::opening());
        let intent = quantick_ui_model::alerts::Intent::Apply(opening);
        <quantick_ui_model::alerts::Model as quantick_ui_model::Model>::update(
            &mut self.alerts.model_state,
            intent,
        );
    }
    fn show_popup(&mut self, popup: AgentPopup) {
        let _ = (self.popup).update(quantick_ui_model::agent_popup::Intent::Show(popup));
    }
    fn sound_alert(&mut self) -> Option<String> {
        let cue = [quantick_strategy::sound::Cue::default()];
        self.audio.alerts.play(&cue).err().map(ToOwned::to_owned)
    }
    fn describe(
        &mut self,
        tabs: &mut super::ArrangementHost,
        command: Command,
    ) -> Result<Status, ControlError> {
        let intent = quantick_ui_model::strategy_describe::Intent::Command(command);
        super::strategy_describe_wiring::dispatch(self.describe, tabs, intent).map(Status::from)
    }
}

impl ThemeChrome for ArrangementLender<'_> {
    fn publish_theme(&mut self, appearance: &quantick_appearance::Appearance) {
        if let Some(ctx) = self.context {
            crate::theme::sync(ctx, appearance);
        }
    }
}

/// Start the feed `feed_id` serves `symbol` from, on `provider`: the spawn
/// the adapter's [`open_market`] and workspace restore open a tab on.
///
/// One feed per tab, resolved per symbol: a MetaTrader tab binds the port
/// `[metatrader.ports]` maps its symbol to (`endpoint_for`), so two MT5 tabs
/// on different symbols listen on different ports and each finds its own
/// bridge. Two tabs on the *same* MT5 symbol is allowed and means one port
/// for two listeners: the second loses the bind and shows the feed's own
/// MT5_BIND_FAILED notice, which is the honest answer rather than a silently
/// dead chart.
///
/// [`open_market`]: quantick_shell_runtime::arrangement_adapter::ArrangementAdapter::open_market
pub(super) fn spawn_feed(
    config: &AppConfig,
    provider: ProviderKind,
    feed_id: &str,
    symbol: &str,
) -> FeedHandle {
    let (plugin, shelf) = (
        config.plugin_id_of(feed_id),
        quantick_shell_runtime::paper_home::shelf_dir(),
    );
    quantick_feed::spawn_for_feed(provider, plugin, symbol, &config.metatrader, shelf)
}
