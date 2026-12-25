#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The headless UI model through its public types alone, as the app drives
//! it: a tab's panes read and written through their layout, and a pane's
//! canvas menu read into entries, one picked and applied, then read again.

use std::path::PathBuf;
use std::time::Instant;

use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_chart::indicator_registry::IndicatorRegistry;
use quantick_chart::indicator_views::IndicatorViews;
use quantick_chart::pane_series::PaneSeriesRead;
use quantick_chart::state::{BarSpec, ChartState, SpecSelector};
use quantick_chart::style::ChartStyle;
use quantick_chart_interaction::pane::{MenuIntent, Model, PaneSide};
use quantick_chart_interaction::pane_menu::{Entry, Kind, describe};
use quantick_drawings::gesture::PaneGestures;
use quantick_drawings::{DrawingTool, Drawings, NullPresetHost};
use quantick_engine::bar_registry::BUILTIN_BARS;
use quantick_layers::{ChartLayer, LayerActions, LayerState};
use quantick_paper::PaperAccount;
use quantick_session::pane_flow::OrderflowPane;
use quantick_session::pane_layers::{PaneLayerRead, PaneLayerWrite};
use quantick_session::pane_stack::{StackPane as _, TabPane as _};
use quantick_session::paper::TabPaper;
use quantick_session::series::PaneSeries;
use quantick_session::strategies::TabStrategies;
use quantick_session::tab::Tab;
use quantick_session::tab::test_support::{FakePort, TestPane, TestTab};
use quantick_session::tab_core::Now;
use quantick_sources::config::ProviderKind;
use quantick_stores::indicator_state::SavedKind;
use quantick_stores::market_settings::MarketSettingsStore;
use quantick_stores::pane_style::PanePresentation;
use quantick_stores::script_library::ScriptLibrary;
use quantick_ui_model::indicator_layout::{IndicatorEdit, IndicatorLayout};
use quantick_ui_model::pane_menu::{PaneMenuRead, facts};
use quantick_ui_model::pane_menu_apply::{
    MenuPane, MenuWindow, PaneMenuWrite, apply_menu, menu_read,
};
use quantick_ui_model::tab_layout::{LayoutRead, PaneByAddress as _, Tabs};
use quantick_workspace::arrangement::{Arrangement, TabId};
use quantick_workspace::layout_commit::LayoutSave;
use quantick_workspace::layout_document::LayoutBook;
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::lifetime::WorkspaceId;
use quantick_workspace::market_settings::MarketSettings;

quantick_test_support::scratch!();

const TAB: u64 = 7;
const WORKSPACE: WorkspaceId = WorkspaceId(1);

/// A tab on `binance`/`TESTUSDT` with its flow pane and one context pane,
/// both seeded on the book's starting layout.
struct Desk {
    tabs: Arrangement<TestTab>,
    registry: IndicatorRegistry,
    store: LayoutStore,
    library: ScriptLibrary,
    orders: quantick_ui_model::input_orders::InputOrders,
}

impl Desk {
    fn new() -> Self {
        let now = Now {
            at: Instant::now(),
            wall_ms: 0,
        };
        let dir = thread_dir("public-api-tab");
        let (feed, symbol) = ("binance".into(), "TESTUSDT".into());
        let mut tab = Tab::new(
            10,
            feed,
            symbol,
            BarSpec::Tick(50),
            FakePort::default(),
            dir,
            now,
        );
        tab.time_panes.push(TestPane::time(11, 60_000));
        let mut tabs = Arrangement::new(WORKSPACE, TabId(TAB), tab);
        let mut store = LayoutStore::new(LayoutBook::starter(Vec::new()), "unused".into(), false);
        let named = Some(store.book().active_id());
        for pane in tabs.runtime_mut(0).panes_mut() {
            let pane: &mut TestPane = pane;
            pane.layout.view = store.session_mut().register_in(TAB, pane.id, named);
            store.session_mut().seed(pane.id, None, None);
        }
        store.take_flush();
        Self {
            tabs,
            registry: IndicatorRegistry::new(WORKSPACE),
            store,
            library: ScriptLibrary::default(),
            orders: Default::default(),
        }
    }

    fn layout(&mut self) -> IndicatorLayout<'_, Tabs<&mut Arrangement<TestTab>>> {
        IndicatorLayout {
            panes: Tabs(&mut self.tabs),
            registry: &mut self.registry,
            store: &mut self.store,
            library: &self.library,
            orders: &mut self.orders,
            now: Instant::now(),
        }
    }
}

/// The strip's layout reads answer for both panes, an indicator added on the
/// flow pane shows on the context pane too under one save, and removing it
/// from the context pane takes both away.
#[test]
fn a_tab_keeps_its_panes_on_one_layout_through_an_indicator_edit() {
    let mut desk = Desk::new();
    let active = desk.store.book().active_id();
    let reads = LayoutRead {
        tabs: &desk.tabs,
        store: &desk.store,
    };
    assert_eq!(reads.pane_layout(TAB, PaneSide::Flow), active);
    assert_eq!(reads.pane_layout(TAB, PaneSide::Time(0)), active);
    assert_eq!(reads.shown_count(active), 0);

    let flow = desk
        .tabs
        .pane_at_mut((TAB, PaneSide::Flow))
        .unwrap()
        .core_mut();
    let added = desk
        .registry
        .attach_native(flow, (TAB, PaneSide::Flow), "native.ema");
    desk.layout().apply(IndicatorEdit::Attached(added));
    for pane in desk.tabs.runtime_mut(0).panes_mut() {
        pane.indicator_worker.flush();
        pane.apply_indicator_events();
    }
    assert_eq!(desk.store.take_flush(), LayoutSave::Write);
    assert_eq!(desk.store.take_flush(), LayoutSave::Wait, "one save");
    let kinds = desk.registry.slot_kinds().to_vec();
    assert_eq!(kinds.len(), 2, "one slot per pane");
    for (target, kind) in &kinds {
        assert_eq!(
            *kind,
            SavedKind::Native {
                id: "native.ema".into()
            }
        );
        let at = (target.tab, target.side);
        assert_eq!(desk.tabs.pane_at(at).unwrap().indicators.all().len(), 1);
    }

    let on_context = kinds
        .iter()
        .find(|(target, _)| target.side == PaneSide::Time(0));
    desk.layout()
        .apply(IndicatorEdit::Remove(on_context.unwrap().0));
    assert!(desk.registry.slot_kinds().is_empty());
    for side in [PaneSide::Flow, PaneSide::Time(0)] {
        assert!(
            desk.tabs
                .pane_at((TAB, side))
                .unwrap()
                .indicators
                .all()
                .is_empty()
        );
    }
}

/// The order-flow owner: the real headless pane behind a view that derefs to
/// it, as the app lends it.
struct Flow(OrderflowPane<TestThreads>);

impl std::ops::Deref for Flow {
    type Target = OrderflowPane<TestThreads>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Flow {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl quantick_session::pane_layers::FlowLayers for Flow {
    fn config(&self) -> &quantick_orderflow::HeatmapConfig {
        quantick_session::pane_layers::FlowLayers::config(&self.0)
    }
    fn edit_config(
        &mut self,
        edit: &mut dyn FnMut(&mut quantick_orderflow::HeatmapConfig),
    ) -> bool {
        quantick_session::pane_layers::FlowLayers::edit_config(&mut self.0, edit)
    }
}

/// A tick pane with its order-flow owner, and the window's hosts.
struct Pane {
    layers: LayerState,
    flow: Option<Flow>,
    series: PaneSeries,
    spec: SpecSelector,
    presentation: PanePresentation,
    drawings: Drawings<DrawingTool>,
    indicators: IndicatorViews,
    model: Model,
    gestures: PaneGestures,
    price_view: quantick_chart::price_view::PriceView,
}

impl Pane {
    fn new() -> Self {
        let rule = BUILTIN_BARS.parse("tick:50").expect("a builtin rule");
        Self {
            layers: LayerState::default(),
            flow: Some(Flow(quantick_session::pane_flow::test_support::pane())),
            series: PaneSeries::new(ChartState::new(rule)),
            spec: SpecSelector::new(rule),
            presentation: PanePresentation::default(),
            drawings: Drawings::default(),
            indicators: IndicatorViews::new(),
            model: Model::default(),
            gestures: PaneGestures::default(),
            price_view: quantick_chart::price_view::PriceView::default(),
        }
    }

    fn series(&self) -> PaneSeriesRead<'_> {
        self.series.read(&self.spec)
    }

    /// The canvas menu's entries as the pane reads them now.
    fn menu(&self, market: &MarketSettingsStore, style: &ChartStyle) -> Vec<Entry> {
        let layers = PaneLayerRead {
            layers: &self.layers,
            orderflow: self.flow.as_ref(),
            state: &self.series.state,
            footprint: &self.presentation.footprint,
            style: &self.presentation.candles,
            drawings: &self.drawings,
        };
        let pane = MenuPane {
            layers,
            indicators: &self.indicators,
            series: self.series(),
            on_tape: false,
            lane_reference_ms: None,
            drawings_key: None,
            trades: self.price_view.trades(),
        };
        let read: PaneMenuRead<'_, Flow> = menu_read(
            pane,
            market,
            None,
            ProviderKind::Binance.capabilities(),
            style,
        );
        describe(&self.model, &facts(&read, &self.model))
    }

    fn write(&mut self) -> PaneMenuWrite<'_, Flow> {
        PaneMenuWrite {
            layer: PaneLayerWrite {
                pane: 9,
                layers: &mut self.layers,
                orderflow: self.flow.as_mut(),
                state: &self.series.state,
                presentation: &mut self.presentation,
                drawings: &mut self.drawings,
            },
            model: &mut self.model,
            gestures: &mut self.gestures,
            price_view: &mut self.price_view,
            series: self.series.read(&self.spec),
            drawings_key: None,
        }
    }
}

/// The row for `layer`, wherever the menu nests it.
fn row(entries: &[Entry], layer: ChartLayer) -> Option<&Entry> {
    entries.iter().find_map(|entry| match &entry.kind {
        Kind::Submenu(children) | Kind::Indent { children, .. } | Kind::Scroll { children, .. } => {
            row(children, layer)
        }
        Kind::Check { .. } if entry.label == layer.label() => Some(entry),
        _ => None,
    })
}

/// The checked state and the choice a click on `layer`'s row makes.
fn layer_row(entries: &[Entry], layer: ChartLayer) -> (bool, MenuIntent) {
    match row(entries, layer).map(|entry| &entry.kind) {
        Some(Kind::Check {
            checked, choice, ..
        }) => (*checked, choice.clone()),
        _ => panic!("the menu has no check row for {layer:?}"),
    }
}

/// A layer row picked from the canvas menu writes the pane's layer state, and
/// the menu read again shows the choice.
#[test]
fn a_canvas_menu_choice_lands_on_the_pane_and_the_next_read_shows_it() {
    let mut pane = Pane::new();
    let market = MarketSettingsStore::new(MarketSettings::default(), PathBuf::new(), false);
    let style = ChartStyle::default();
    let (before, choice) = layer_row(&pane.menu(&market, &style), ChartLayer::Bubbles);
    assert_eq!(
        choice,
        MenuIntent::SetLayerVisible {
            layer: ChartLayer::Bubbles,
            visible: !before,
        },
        "a click sets the other value",
    );

    let mut actions = LayerActions::default();
    let mut strategies = TabStrategies::default();
    let mut paper = TabPaper::new(PaperAccount::with_trades_dir(PathBuf::new()));
    let mut market_host =
        MarketSettingsStore::new(MarketSettings::default(), PathBuf::new(), false);
    let window = MenuWindow::new(
        (&mut market_host, &mut actions),
        (&mut strategies, &mut paper),
        &NullPresetHost,
        false,
        Instant::now(),
    );
    let outcome = apply_menu(pane.write(), window, choice);
    assert!(!outcome.missed, "the pane owns the choice");

    let (after, _) = layer_row(&pane.menu(&market, &style), ChartLayer::Bubbles);
    assert_eq!(after, !before, "the next read shows the choice");
}
