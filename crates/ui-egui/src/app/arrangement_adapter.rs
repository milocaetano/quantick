//! The window's side of the arrangement adapter
//! ([`quantick_shell_runtime::arrangement_adapter`]): the surfaces it lends as
//! the adapter's [`ArrangementChrome`] and the owners' [`TradingChrome`],
//! [`ThemeChrome`] and [`DeskChrome`], and the feed a new tab opens on —
//! spawned here, where the feed host lives, and adopted there.
use super::layout_wiring::LayoutLender;
use super::workspace_calls::WorkspaceCalls;
use crate::pane::PaneSide;
use crate::shell::{EguiShell, Tab};
use crate::state::BarConfiguration;
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::surfaces::settings_window::View as SettingsView;
use crate::toolrail::ToolRailExt as _;
use eframe::egui;
use quantick_control_handlers::market_palette::{MarketTabs, TabOpening};
use quantick_control_handlers::owner_fault::OwnerFault;
use quantick_control_wire::settings_sections::SettingsSection;
use quantick_engine::civil::TzOffset;
use quantick_feed::FeedHandle;
use quantick_session::workspace_menu::WorkspaceMenuState;
use quantick_shell_runtime::arrangement_adapter::{ArrangementChrome, ChromeCapture, StripAsk};
use quantick_shell_runtime::layout_adapter::LayoutChrome;
use quantick_shell_runtime::workspace_owners::{DeskChrome, ThemeChrome, TradingChrome};
use quantick_stores::config::{AppConfig, ProviderKind};
use quantick_ui_model::layout_dialogs::{Effects, Intent};
use quantick_ui_model::settings_window::Model as SettingsModel;
use quantick_ui_model::tool_rail::ToolboxDock;
use quantick_workspace::dock::DockTab;
use quantick_workspace::market_list::OpenChoice;
use std::time::Instant;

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
    pub(super) settings: &'a mut crate::surfaces::Adapter<SettingsModel, SettingsView>,
    pub(super) context: Option<&'a eframe::egui::Context>,
    #[cfg(any(feature = "scenario-harness", test))]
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
        (self.layout.drawing_chrome).restore_inspector_position(position);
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
    fn settle_strip(&mut self, asked: StripAsk<EguiShell>, tz: TzOffset) {
        super::menu_bar::settle_strip(self.palette, tz, asked);
    }
    fn workspace_menu(&mut self) -> &mut WorkspaceMenuState {
        &mut self.window_menu.tab_workspace
    }
    #[cfg(any(feature = "scenario-harness", test))]
    fn harness_footprint(&self) -> bool {
        self.harness.footprint()
    }
    #[cfg(any(feature = "scenario-harness", test))]
    fn harness_candle_width(&self) -> Option<f32> {
        self.harness.candle_width()
    }
}

impl TradingChrome<EguiShell> for ArrangementLender<'_> {
    fn centre_flow_on_trade(&mut self, tab: &mut Tab, opened: i64, closed: i64) {
        super::frame::panels::center_flow_on_trade(tab, opened, closed, false);
    }
}

impl DeskChrome for ArrangementLender<'_> {
    fn open_settings(&mut self, section: SettingsSection) {
        let viewport = (self.window_menu.windows_viewport).unwrap_or(egui::ViewportId::ROOT);
        super::chrome::settings::open(self.window_menu, self.settings, viewport, section);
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

/// The palette's tab moves, over the window's own fields.
impl MarketTabs for &mut WorkspaceCalls<'_> {
    fn focus_tab(&mut self, index: usize) {
        self.arrangement_adapter().focus_tab(index);
    }
    fn open_tab(&mut self, choice: &OpenChoice, bar: Option<BarConfiguration>) -> TabOpening {
        let mut adapter = self.arrangement_adapter();
        let shown = adapter.tabs.active_index();
        let (feed, symbol) = (choice.feed_id.clone(), choice.symbol.clone());
        adapter.open_market(feed, symbol, bar, None, spawn_feed);
        let timeframes = super::saved_context_intervals(&choice.context_bars, None);
        adapter.active_tab_mut().canvas.open_context_on(&timeframes);
        let tab = adapter.tabs.active_id();
        let sync = adapter.workspace.files.book_mut().sync_mut();
        sync.join(tab, choice.arrival());
        (choice.background).then(|| adapter.tabs.select(shown));
        Ok(tab)
    }
    fn set_flow_bar(&mut self, tab: u64, bar: BarConfiguration) -> Result<(), OwnerFault> {
        self.arrangement_adapter().set_flow_bar(tab, bar)
    }
}
