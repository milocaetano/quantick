//! A tab as the desk records it, and what a new tab inherits, decided over a
//! read-only port.
//!
//! Contract: [`TabRecordRead`] and [`PaneRecordRead`] only read. The session
//! tab implements the first here, and every session pane the second
//! through its core; each keeps its state and every write; this module answers the saved row ([`saved_tab_of`]), the recipe a
//! tab shows ([`shown_recipe`]), the cheap signal that moves with it
//! ([`recipe_signal`]), the bar rules a recipe puts on the panes
//! ([`put_bar_rules`]) and the rest it puts on each pane through the pane's
//! own write door ([`put_pane_recipe`]), the "Open a market" listing
//! ([`market_snapshot`]) and the plan a new tab opens on ([`TabInheritance`]).

use crate::error::ModelError;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use quantick_chart::price_view::PriceView;
use quantick_chart::state::BarConfiguration;
use quantick_chart::style::ChartStyle;
use quantick_chart_interaction::pane::PaneSide;
use quantick_control_wire::settings_sections::{SettingSwitch, SwitchValues};
use quantick_engine::civil::TzOffset;
use quantick_layers::{ChartLayer, apply_states, recipe_layers, recipe_states};
use quantick_session::HistorySettings;
use quantick_session::series::PaneSeries;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_stores::config::AppConfig;
use quantick_stores::footprint_config::FootprintConfig;
use quantick_stores::pane_setting::{self, PANE_SETTINGS, PaneRead, PaneWrite};
use quantick_stores::symbols_file::AddedSymbols;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_workspace::arrangement::{Arrangement, TabId, TabRuntime};
use quantick_workspace::arrangement_document::{
    DeclaredLayout, LAYOUT_UNRECORDED, SavedChrome, SavedFocus, SavedPaneStyle, SavedTab,
};
use quantick_workspace::canvas::CanvasState;
use quantick_workspace::dock::DockTab;
use quantick_workspace::indicator_document::SavedIndicator;
use quantick_workspace::layout_document::{LayoutBook, LayoutId};
use quantick_workspace::market_list::{MarketSnapshot, OpenMarket, RecentMarkets};
use quantick_workspace::orderflow_panel::OrderFlowPanel;
use quantick_workspace::session::LayoutSession;
use quantick_workspace::workspace_book::{WorkspaceBook, capture_recipe};
use quantick_workspace::workspace_recipe::WorkspaceRecipe;

use crate::pane_menu_apply::PaneMenuWrite;
use quantick_backpressure::worker::WorkerThreads;
use quantick_session::pane_core::{PaneCore, PaneFlow};
use quantick_session::pane_layers::{FlowLayers, PaneLayerRead};

/// One chart pane, as the record reads it.
pub trait PaneRecordRead {
    /// The order-flow owner the layer answers read.
    type Flow: FlowLayers;
    fn series(&self) -> &PaneSeries;
    /// The bar rule the trader chose, the one a record must keep: the bars
    /// shown lag it while they are cut again.
    fn chosen_spec(&self) -> BarConfiguration {
        *self.series().state.spec()
    }
    /// [`Self::chosen_spec`] as a config spells it.
    fn chosen_bars(&self) -> String {
        self.chosen_spec().to_config_string()
    }
    /// Current layout membership, or the pending opening choice.
    fn layout_id(&self) -> Option<LayoutId>;
    /// Whether the on-chart indicator legend is folded to its puck.
    fn legend_collapsed(&self) -> bool;
    /// The layer answers, and the candle style and footprint they read.
    fn layer_read(&self) -> PaneLayerRead<'_, Self::Flow>;
    /// The price axis: which way up it is drawn, and whether its drag flips.
    fn price_view(&self) -> &PriceView;
}

/// Any session pane, read off the core it derefs to.
impl<P, T, F> PaneRecordRead for P
where
    P: std::ops::Deref<Target = PaneCore<T, F>>,
    T: WorkerThreads + 'static,
    F: FlowLayers + PaneFlow + 'static,
{
    type Flow = F;
    fn series(&self) -> &PaneSeries {
        &self.series
    }
    fn chosen_spec(&self) -> BarConfiguration {
        PaneCore::chosen_spec(self)
    }
    fn layout_id(&self) -> Option<LayoutId> {
        PaneCore::layout_id(self)
    }
    fn legend_collapsed(&self) -> bool {
        self.legend_collapsed
    }
    fn layer_read(&self) -> PaneLayerRead<'_, F> {
        PaneCore::layer_read(self)
    }
    fn price_view(&self) -> &PriceView {
        self.price_view_of(quantick_orderflow::LaneSide::Trail)
    }
}

/// One market tab, as the record reads it: the market itself through
/// [`TabRuntime`], its canvas facts and its panes.
pub trait TabRecordRead: TabRuntime {
    type Pane: PaneRecordRead;
    fn flow_pane(&self) -> &Self::Pane;
    /// The context panes, top to bottom.
    fn context_panes(&self) -> &[Self::Pane];
    /// Which charts the canvas shows, in the file's words.
    fn declared_layout(&self) -> DeclaredLayout;
    fn canvas_state(&self) -> &CanvasState;
    /// The context column's share of the canvas width.
    fn split_fraction(&self) -> f32;
    /// Context pane shares, top to bottom; zero means automatic sizing.
    fn context_height_shares(&self) -> Vec<f32>;
    /// Folded context panes, top to bottom.
    fn context_collapsed_slots(&self) -> Vec<bool>;
    /// The pane the chrome speaks for.
    fn focused_side(&self) -> PaneSide;
    fn candle_styles(&self) -> Vec<SavedPaneStyle>;
    fn orderflow_panel(&self) -> &OrderFlowPanel;
    /// Whether the tab replays a recording, and whether a trade has arrived.
    fn feed_link(&self) -> (bool, bool);
}

/// The session tab, as the record reads it.
impl<S: TabShell> TabRecordRead for Tab<S>
where
    S::Pane: PaneRecordRead,
{
    type Pane = S::Pane;
    fn flow_pane(&self) -> &S::Pane {
        &self.flow_pane
    }
    fn context_panes(&self) -> &[S::Pane] {
        &self.time_panes
    }
    fn declared_layout(&self) -> DeclaredLayout {
        self.canvas.layout.into()
    }
    fn canvas_state(&self) -> &CanvasState {
        &self.canvas.state
    }
    fn split_fraction(&self) -> f32 {
        self.canvas.split_fraction
    }
    fn context_height_shares(&self) -> Vec<f32> {
        self.canvas.context_height_shares()
    }
    fn context_collapsed_slots(&self) -> Vec<bool> {
        self.canvas.context_collapsed_slots()
    }
    fn focused_side(&self) -> PaneSide {
        Tab::focused_side(self)
    }
    fn candle_styles(&self) -> Vec<SavedPaneStyle> {
        Tab::candle_styles(self)
    }
    fn orderflow_panel(&self) -> &OrderFlowPanel {
        &self.tape().settings_panel
    }
    fn feed_link(&self) -> (bool, bool) {
        (
            self.link.replay.is_some(),
            self.link.latest_trade_ms.is_some(),
        )
    }
}

/// The file's focus word and slot, both ways, beside the side a tab holds.
pub trait SavedFocusExt: Sized {
    /// The file's two words plus the slot, from the side the tab holds.
    ///
    /// Split into a word and a number rather than a third word per slot:
    /// `focus = "time"` is what every workspace written so far says, and a
    /// file that says it still opens on the top context chart — which is the
    /// only one those files could have meant.
    #[must_use]
    fn from_side(side: PaneSide) -> (Self, usize);
    /// The side a saved word and slot name. See [`Self::from_side`].
    #[must_use]
    fn to_side(self, slot: usize) -> PaneSide;
}
impl SavedFocusExt for SavedFocus {
    fn from_side(side: PaneSide) -> (Self, usize) {
        match side {
            PaneSide::Flow => (Self::Flow, 0),
            PaneSide::Time(slot) => (Self::Time, slot),
        }
    }
    fn to_side(self, slot: usize) -> PaneSide {
        match self {
            Self::Flow => PaneSide::Flow,
            Self::Time => PaneSide::Time(slot),
        }
    }
}

/// Every pane of `tab`, flow first, then the context panes top to bottom.
fn panes<T: TabRecordRead>(tab: &T) -> impl Iterator<Item = &T::Pane> {
    std::iter::once(tab.flow_pane()).chain(tab.context_panes())
}

/// The pane `side` names; a context slot not built yet falls back to the flow
/// pane, as the tab's own lookup does.
fn pane_at<T: TabRecordRead>(tab: &T, side: PaneSide) -> &T::Pane {
    match side {
        PaneSide::Time(slot) => tab.context_panes().get(slot),
        PaneSide::Flow => None,
    }
    .unwrap_or_else(|| tab.flow_pane())
}

/// One tab as the desk records it, apart from the workspace book's fields.
pub fn saved_tab_of<T: TabRecordRead>(tab: &T) -> SavedTab {
    let (flow, context) = (tab.flow_pane(), tab.context_panes());
    let (context_collapsed, flow_collapsed) = tab.canvas_state().flow_side_folds();
    let (focus, focus_slot) = SavedFocus::from_side(tab.focused_side());
    let unrecorded = |pane: &T::Pane| pane.layout_id().map_or(LAYOUT_UNRECORDED, |id| id.0);
    SavedTab {
        window: None,
        candle_styles: tab.candle_styles(),
        feed: tab.feed().to_owned(),
        symbol: tab.symbol().to_owned(),
        layout: tab.declared_layout(),
        split_fraction: Some(tab.split_fraction()),
        context_collapsed,
        flow_collapsed,
        context_heights: tab.context_height_shares(),
        context_panes_collapsed: tab.context_collapsed_slots(),
        focus: Some(focus),
        focus_slot,
        flow_bars: flow.chosen_bars(),
        // Only a pane that exists has an interval worth recording; a tab that
        // never showed the split restores on the default, which is what it had.
        time_bars: context.first().map(|pane| pane.chosen_bars()),
        context_bars: context.iter().map(|pane| pane.chosen_bars()).collect(),
        flow_layout: flow.layout_id().map(|layout| layout.0),
        context_layouts: context.iter().map(unrecorded).collect(),
        flow_legend_collapsed: flow.legend_collapsed(),
        // A tab with no time pane has no second legend, and `false` is what it
        // will restore into when one is opened: a pane that never existed
        // cannot have been folded.
        time_legend_collapsed: context.first().is_some_and(|pane| pane.legend_collapsed()),
        workspace: None,
        protected_default: false,
        workspace_parked: Default::default(),
        workspace_copy: None,
        workspace_settled: None,
        orderflow_panel: tab.orderflow_panel().clone(),
    }
}

/// The arrangement's read half: the tabs and the chrome owners a startup
/// workspace and a named one describe identically, so both capture through
/// [`Self::capture_arrangement`].
pub struct ArrangementRead<'a, T> {
    pub tabs: &'a Arrangement<T>,
    pub config: &'a AppConfig,
    pub toolrail: &'a crate::tool_rail::State,
    pub tz: &'a TzOffset,
    pub dock: &'a crate::dock::State,
    pub switches: &'a SwitchValues,
    pub record_deals: Option<bool>,
    pub history: &'a HistorySettings,
    pub inspector: &'a crate::drawing_chrome::inspector::State,
}
impl<T> Clone for ArrangementRead<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for ArrangementRead<'_, T> {}

impl<T: TabRecordRead> ArrangementRead<'_, T> {
    /// The presented tabs, each stamped with its fields in `book`, and the
    /// chrome as they stand. The book is an argument, not a field: it lives
    /// in the workspace files, which the desk write borrows to commit.
    pub fn capture_arrangement(&self, book: &WorkspaceBook) -> (Vec<SavedTab>, SavedChrome) {
        let saved = |id| {
            let mut saved = saved_tab_of(self.tabs.by_id(id)?);
            book.stamp_saved_tab(id, &mut saved);
            let owner = self.tabs.windows().owner(TabId(id));
            saved.window = owner.map(|window| window.0).filter(|window| *window != 0);
            Some(saved)
        };
        let tabs = self.tabs.iter_presented_ids().filter_map(saved).collect();
        let seeded_span = self.config.history.reach_span_minutes;
        let (history_reach_span_minutes, history_reach) = self.history.saved_reach(seeded_span);
        let mut chrome = SavedChrome {
            timezone_minutes: self.tz.minutes(),
            dock_visible: self.dock.visible(),
            dock_tab: self.dock.tab().and_then(DockTab::saved),
            rail_visible: self.toolrail.visible,
            rail_dock: crate::tool_rail::saved_rail_dock(self.toolrail.dock),
            // The switches are put below, by the table.
            perf_readings: false,
            progressive_history: false,
            venue_lead_in: false,
            switches: BTreeMap::new(),
            // Never written any more: the stars are a standing choice and live
            // at the top of the file. An arrangement that carried a copy would
            // be an arrangement that could overwrite them on open.
            record_deals: self.record_deals,
            history_reach_span_minutes,
            history_reach,
            inspector_position: self.inspector.remembered_position(),
            orderflow_folds: self.tabs.panel_folds().clone(),
        };
        let shown = crate::settings_window::shown_switches(self.switches, self.history);
        for switch in SettingSwitch::ALL {
            chrome.set_switch(switch.id(), shown.on(switch), switch.row().default);
        }
        (tabs, chrome)
    }
}

/// What `tab` shows as a recipe, before its canvas is laid on: the saved row,
/// each pane's layer switches and pane settings.
pub fn shown_recipe<T: TabRecordRead>(
    tab: &T,
    style: &ChartStyle,
    window: &FootprintConfig,
    layouts: &LayoutBook,
) -> WorkspaceRecipe {
    let layers: Vec<_> = (panes(tab))
        .map(|pane| recipe_layers(pane.layer_read().states(style)))
        .collect();
    let mut recipe = capture_recipe(&saved_tab_of(tab), layouts, &layers);
    for (index, pane) in panes(tab).enumerate() {
        pane_setting::capture(
            &mut recipe,
            index,
            settings_read(pane, window),
            PANE_SETTINGS,
        );
    }
    recipe
}

/// A cheap reading of everything [`shown_recipe`] reads, which moves whenever
/// the recipe can have; `tab` is `None` once it closed. Runs on the upkeep
/// path, so it formats nothing and clones no recipe.
pub fn recipe_signal<T: TabRecordRead>(
    tab: Option<&T>,
    layouts_revision: u64,
    style: &ChartStyle,
    window: &FootprintConfig,
) -> u64 {
    let mut hash = DefaultHasher::new();
    layouts_revision.hash(&mut hash);
    if let Some(tab) = tab {
        let canvas = tab.canvas_state();
        let (context, flow) = canvas.flow_side_folds();
        let canvas = (quantick_workspace::canvas::signal(canvas), context, flow);
        (canvas, tab.split_fraction().to_bits()).hash(&mut hash);
        tab.context_collapsed_slots().hash(&mut hash);
        for share in tab.context_height_shares() {
            share.to_bits().hash(&mut hash);
        }
        for pane in panes(tab) {
            let read = pane.layer_read();
            read.style.revision().hash(&mut hash);
            let spec = pane.chosen_spec();
            pane_setting::hash_into(settings_read(pane, window), PANE_SETTINGS, &mut hash);
            (pane.layout_id(), read.mask(style)).hash(&mut hash);
            (spec.id(), spec.parameter(), spec.choice()).hash(&mut hash);
        }
    }
    hash.finish()
}

/// Put `recipe`'s bar rules on the panes through `set`, over the rules
/// `current` records: the recipe wins where it names one, elsewhere a pane
/// keeps its own. A rule that does not parse, or that the pane refuses, is
/// logged and the pane keeps its own rule.
pub fn put_bar_rules(
    current: &SavedTab,
    recipe: &WorkspaceRecipe,
    mut set: impl FnMut(usize, BarConfiguration) -> Result<(), ModelError>,
) {
    let rules = &quantick_engine::bar_registry::BUILTIN_BARS;
    for (address, rule) in recipe.rules_over(&current.flow_bars, &current.context_bars) {
        let parsed = rules
            .parse(rule)
            .map_err(|error| ModelError::invalid(error.to_string()));
        if let Err(error) = parsed.and_then(|spec| set(address, spec)) {
            tracing::warn!(target: "quantick::workspace", address, rule, %error, "WORKSPACE_BAR_RULE_REFUSED: the pane keeps its own rule");
        }
    }
}

/// Put the rest of `recipe`'s keeping for the pane at `index` on it: its
/// layer switches over `registered` (the footprint's own setup dropped first
/// when the recipe resets presentation), and its pane settings over the
/// window's `window` footprint setup.
pub fn put_pane_recipe<F: FlowLayers>(
    pane: PaneMenuWrite<'_, F>,
    recipe: &WorkspaceRecipe,
    index: usize,
    registered: &[ChartLayer],
    window: &FootprintConfig,
) {
    let (mut layer, reset) = (pane.layer, recipe.reset_presentation);
    if reset {
        layer.presentation.footprint.config.set_own(None);
    }
    apply_states(
        &mut layer,
        &recipe_states(registered, recipe.for_pane(index).1, reset),
    );
    let footprint = Some((&mut layer.presentation.footprint.config, window));
    let mut settings = PaneWrite {
        view: pane.price_view,
        footprint,
        lane: layer.orderflow.map(|door| door as _),
    };
    pane_setting::apply(recipe, index, &mut settings, PANE_SETTINGS);
}

/// What the pane settings read on `pane`, its footprint resolved over the
/// window's `window` setup.
fn settings_read<'a, P: PaneRecordRead>(pane: &'a P, window: &'a FootprintConfig) -> PaneRead<'a> {
    let footprint = pane.layer_read().footprint.config.resolve(window);
    PaneRead {
        view: pane.price_view(),
        footprint: Some(footprint),
        lane: (pane.layer_read().orderflow).map(|flow| &flow.config().live_lane),
    }
}

/// The symbols of `tabs` that are still open, in the order asked.
pub fn symbols_of<T: TabRuntime>(open: &Arrangement<T>, tabs: &[u64]) -> Vec<String> {
    let symbol = |id: &u64| Some(open.by_id(*id)?.symbol().to_owned());
    tabs.iter().filter_map(symbol).collect()
}

/// The arrangement a new tab's workspace starts from: the layout its feed
/// declares, else the default, carrying the active layout's indicators.
pub fn new_tab_recipe<T: TabRuntime>(
    tab: Option<&T>,
    config: &AppConfig,
    indicators: &[SavedIndicator],
) -> WorkspaceRecipe {
    let feed = tab.and_then(|tab| config.feed(tab.feed()));
    let declared = feed.and_then(|feed| feed.default_layout);
    WorkspaceRecipe::new_tab_arrangement(declared.unwrap_or_default(), indicators)
}

/// The last close the flow chart shows, as the listing prints it.
pub fn last_price<P: PaneRecordRead>(pane: &P) -> Option<String> {
    let bar = pane.series().state.bars().last()?;
    Some(bar.close.to_string())
}

/// What "Open a market" lists: the config's markets and the open tabs.
pub fn market_snapshot<T: TabRecordRead>(
    tabs: &Arrangement<T>,
    (config, added): (&AppConfig, &AddedSymbols),
    book: &WorkspaceBookStore,
    recent: &RecentMarkets,
) -> MarketSnapshot {
    let (venues, markets) = config.market_catalog(added);
    let open = |(index, tab): (usize, &T)| OpenMarket {
        tab_id: tabs.id_at(index),
        position: index + 1,
        feed_id: tab.feed().to_owned(),
        symbol: tab.symbol().to_owned(),
        asset: config.market_asset(tab.feed(), tab.symbol()),
        workspace: book.tab_row(tabs.id_at(index)).0,
        bar: tab.flow_pane().chosen_bars(),
        context_bars: saved_tab_of(tab).context_bars,
        replay: tab.feed_link().0,
        streaming: tab.feed_link().1,
        price: last_price(tab.flow_pane()),
        trades_per_s: None,
    };
    let active = tabs[tabs.active_index()].flow_pane();
    MarketSnapshot {
        venues,
        markets,
        open: tabs.iter().enumerate().map(open).collect(),
        recent: recent.clone(),
        starter_feed: config.default_feed.clone(),
        workspaces: book.book().list().into_iter().map(|row| row.name).collect(),
        inherited_bar: Some(active.chosen_bars()),
        extras: Default::default(),
    }
}

/// What a new tab takes from the active one it opens beside.
///
/// Opening a second market to compare it against the first is the reason to
/// open one, so the new tab reads like the one the trader was on: its bar
/// rule, the layers it is actually showing, its orientation and its layout.
#[derive(Debug, Clone, PartialEq)]
pub struct TabInheritance {
    /// The bar rule: the one asked for, else the feed's declared
    /// `default_bars`, else the active flow pane's. An explicit rule exists
    /// for a workspace restoring the rule this market was last read on, where
    /// inheriting would quietly discard what the trader saved; a declaration
    /// exists because that market reads differently, which is exactly when
    /// inheriting would mislead.
    pub spec: BarConfiguration,
    /// The layers the active flow pane is *showing*, put back over the preset
    /// the new tab opens on: opening a second market is not a request to bring
    /// back the chrome the trader switched off. The live state, never the map
    /// read off the file at startup, which speaks for every layer and would
    /// undo the switches of the session.
    pub layers: BTreeMap<ChartLayer, bool>,
    /// Orientation travels with the working state: a market opened to compare
    /// against the active one is only comparable the same way up. Per pane;
    /// a context pane the source tab lacks follows its flow chart.
    pub flow_inverted: bool,
    pub time_inverted: bool,
    /// The layout the trader is looking at, which the new chart opens on;
    /// `None` when there was no tab to look at.
    pub layout: Option<LayoutId>,
}

impl TabInheritance {
    /// The plan off `active`, read before the new tab takes the focus.
    /// `declared` is asked only when no rule was.
    pub fn plan<T: TabRecordRead>(
        active: &T,
        asked: Option<BarConfiguration>,
        declared: impl FnOnce() -> Option<BarConfiguration>,
        style: &ChartStyle,
        layouts: Option<&LayoutSession>,
    ) -> Self {
        let flow = active.flow_pane();
        let flow_inverted = flow.price_view().is_inverted();
        let focused = pane_at(active, active.focused_side()).layout_id();
        let time = active.context_panes().first();
        Self {
            spec: (asked.or_else(declared)).unwrap_or_else(|| flow.chosen_spec()),
            layers: flow.layer_read().states(style),
            flow_inverted,
            time_inverted: time.map_or(flow_inverted, |pane| pane.price_view().is_inverted()),
            layout: layouts.map(|session| session.resolve_layout(focused)),
        }
    }
}

#[cfg(test)]
#[path = "tab_record_tests.rs"]
mod tests;
