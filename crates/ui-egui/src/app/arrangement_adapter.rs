//! The window's side of the arrangement adapter
//! ([`quantick_shell_runtime::arrangement_adapter`]): the surfaces it lends as
//! the adapter's [`ArrangementChrome`], and the feed a new tab opens on —
//! spawned here, where the feed host lives, and adopted there.
use super::layout_wiring::LayoutLender;
use super::workspace_calls::WorkspaceCalls;
use crate::pane::PaneSide;
use crate::shell::{EguiShell, Tab};
use crate::state::BarConfiguration;
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::toolrail::ToolRailExt as _;
use quantick_control_handlers::market_palette::{MarketTabs, TabOpening};
use quantick_control_handlers::owner_fault::OwnerFault;
use quantick_shell_runtime::arrangement_adapter::ArrangementChrome;
use quantick_shell_runtime::layout_adapter::LayoutChrome;
use quantick_ui_model::layout_dialogs::{Effects, Intent};
use quantick_ui_model::tab_record;
use quantick_ui_model::tool_rail::ToolboxDock;
use quantick_workspace::arrangement::Transition;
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

/// The arrangement's read half over the window's tabs.
pub(crate) type ArrangementRead<'a> = tab_record::ArrangementRead<'a, Tab>;

/// The painted surfaces a tab or chrome gesture reaches, borrowed for one adapter.
pub(crate) struct ArrangementLender<'a> {
    pub(super) layout: LayoutLender<'a>,
    pub(super) toolrail: &'a mut crate::toolrail::ToolRail,
    pub(super) dock: &'a mut crate::surfaces::dock::DockSurface,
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
    #[cfg(any(feature = "scenario-harness", test))]
    fn harness_footprint(&self) -> bool {
        self.harness.footprint()
    }
    #[cfg(any(feature = "scenario-harness", test))]
    fn harness_candle_width(&self) -> Option<f32> {
        self.harness.candle_width()
    }
}

/// Open `feed_id`/`symbol` in a new tab and make it active.
///
/// Opening a market a tab already holds is allowed — two views of one
/// book are a legitimate thing to want. For MetaTrader that means two
/// listeners on one port, and the second one loses the bind: that tab
/// shows the bridge's own bind-failure notice, which is the honest answer
/// and the reason `[metatrader.ports]` maps a port per symbol.
pub(super) fn open_tab(
    adapter: &mut ArrangementAdapter<'_>,
    feed_id: String,
    symbol: String,
    spec: Option<BarConfiguration>,
) {
    open_with_plan(adapter, feed_id, symbol, spec, None);
}

/// Spawn the feed `feed_id` serves `symbol` from and adopt it, on `opening`
/// when a restore planned the place.
pub(super) fn open_with_plan(
    adapter: &mut ArrangementAdapter<'_>,
    feed_id: String,
    symbol: String,
    spec: Option<BarConfiguration>,
    opening: Option<Transition>,
) {
    if let Some(plan) = &opening
        && let Err(error) = adapter.tabs.validate_transition(plan)
    {
        tracing::error!(target: "quantick::app", schema_version = 1_u8, event_code = "TAB_OPEN_STALE_PLAN", ?error, action = "refuse_open", "the opening plan is no longer current");
        return;
    }
    let Some(provider) = adapter.config.provider_of(&feed_id) else {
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
        &adapter.config.metatrader,
        quantick_shell_runtime::paper_home::shelf_dir(),
    );
    let plugin = adapter.config.plugin_id_of(&feed_id);
    let handle = quantick_feed::spawn_for_feed(provider, plugin, &symbol, mt, shelf);
    match opening {
        Some(plan) => adapter.adopt_planned_tab(feed_id, symbol, handle, spec, plan),
        None => adapter.adopt_tab(feed_id, symbol, handle, spec),
    }
}

/// The palette's tab moves, over the window's own fields.
impl MarketTabs for &mut WorkspaceCalls<'_> {
    fn focus_tab(&mut self, index: usize) {
        arrangement_adapter!(self).focus_tab(index);
    }
    fn open_tab(&mut self, choice: &OpenChoice, bar: Option<BarConfiguration>) -> TabOpening {
        let mut adapter = arrangement_adapter!(self);
        let shown = adapter.tabs.active_index();
        open_tab(
            &mut adapter,
            choice.feed_id.clone(),
            choice.symbol.clone(),
            bar,
        );
        let timeframes = super::saved_context_intervals(&choice.context_bars, None);
        adapter.active_tab_mut().canvas.open_context_on(&timeframes);
        let tab = adapter.tabs.active_id();
        let sync = adapter.workspace.files.book_mut().sync_mut();
        sync.join(tab, choice.arrival());
        (choice.background).then(|| adapter.tabs.select(shown));
        Ok(tab)
    }
    fn set_flow_bar(&mut self, tab: u64, bar: BarConfiguration) -> Result<(), OwnerFault> {
        arrangement_adapter!(self).set_flow_bar(tab, bar)
    }
}
