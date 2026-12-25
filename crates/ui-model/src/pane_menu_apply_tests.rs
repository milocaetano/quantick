//! The pane menus' and header's write side over a fake pane and the real
//! order-flow pane: each choice lands
//! on the owner it names, a choice naming a gone drawing writes nothing, and
//! what only the app can carry out comes back in the outcome.

use std::path::PathBuf;

use super::*;
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_chart::pane_header::{BubbleSample, LayerToggle};
use quantick_chart::state::{ChartState, SpecSelector};
use quantick_chart_interaction::pane::LockMarkPick;
use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_drawings::{
    ChartPoint, DrawingScope, DrawingTool, Drawings, NullPresetHost, ObjectEdit,
};
use quantick_engine::bar_registry::BUILTIN_BARS;
use quantick_layers::{ChartLayer, LayerState};
use quantick_orderflow::{BubbleScaleTarget, LaneView, LaneWindow, TickBubbleStyle};
use quantick_session::series::PaneSeries;
use quantick_sources::config::ProviderKind;
use quantick_stores::pane_style::PanePresentation;
use quantick_strategy::ArmedState;
use quantick_workspace::layout_document::LayoutId;
use quantick_workspace::market_settings::MarketSettings;
use quantick_workspace::orderflow_panel::PanelControl;

/// The order-flow owner: the real headless pane, lent as the app lends it,
/// behind a view that derefs to it.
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

impl FlowLayers for Flow {
    fn config(&self) -> &quantick_orderflow::HeatmapConfig {
        FlowLayers::config(&self.0)
    }
    fn edit_config(
        &mut self,
        edit: &mut dyn FnMut(&mut quantick_orderflow::HeatmapConfig),
    ) -> bool {
        FlowLayers::edit_config(&mut self.0, edit)
    }
}

fn flow() -> Option<Flow> {
    Some(Flow(quantick_session::pane_flow::test_support::pane()))
}

/// The pane's fields, owned here so the tests lend them the way the pane does.
struct Pane {
    id: u64,
    layers: LayerState,
    flow: Option<Flow>,
    series: PaneSeries,
    spec: SpecSelector,
    presentation: PanePresentation,
    drawings: Drawings<DrawingTool>,
    indicators: IndicatorViews,
    model: Model,
    gestures: PaneGestures,
    price_view: PriceView,
    drawings_key: Option<DrawingKey>,
}

impl Pane {
    fn on(bars: &str, flow: Option<Flow>) -> Self {
        let rule = BUILTIN_BARS.parse(bars).expect("a builtin rule");
        Self {
            id: 7,
            layers: LayerState::default(),
            flow,
            series: PaneSeries::new(ChartState::new(rule)),
            spec: SpecSelector::new(rule),
            presentation: PanePresentation::default(),
            drawings: Drawings::default(),
            indicators: IndicatorViews::new(),
            model: Model::default(),
            gestures: PaneGestures::default(),
            price_view: PriceView::default(),
            drawings_key: None,
        }
    }

    /// A tick pane with a tape, and the strategy fixture's rectangle on it.
    fn with_rectangle() -> (Self, DrawingId, AnchoredRectangle) {
        let (drawings, instance) = crate::pane_strategies::tests::armed_rectangle();
        let mut pane = Self::on("tick:50", flow());
        pane.drawings = drawings;
        let id = pane.drawings.items()[0].id;
        (pane, id, AnchoredRectangle(Some(instance)))
    }

    fn write(&mut self) -> PaneMenuWrite<'_, Flow> {
        PaneMenuWrite {
            layer: PaneLayerWrite {
                pane: self.id,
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
            drawings_key: self.drawings_key.as_ref(),
        }
    }

    fn layer_read(&self) -> PaneLayerRead<'_, Flow> {
        PaneLayerRead {
            layers: &self.layers,
            orderflow: self.flow.as_ref(),
            state: &self.series.state,
            footprint: &self.presentation.footprint,
            style: &self.presentation.candles,
            drawings: &self.drawings,
        }
    }

    /// The canvas menu's read, opened on the tape or not.
    fn read<'a>(
        &'a self,
        on_tape: bool,
        market: &MarketSettingsStore,
        style: &'a ChartStyle,
    ) -> PaneMenuRead<'a, Flow> {
        let pane = MenuPane {
            layers: self.layer_read(),
            indicators: &self.indicators,
            series: self.series.read(&self.spec),
            on_tape,
            lane_reference_ms: Some(20_000),
            drawings_key: self.drawings_key.as_ref(),
            trades: self.price_view.trades(),
        };
        menu_read(
            pane,
            market,
            None,
            ProviderKind::Binance.capabilities(),
            style,
        )
    }

    fn drawing(&self) -> &quantick_drawings::Drawing<DrawingTool> {
        &self.drawings.items()[0]
    }
}

/// The armed strategy the fixture rectangle carries, until it is armed.
struct AnchoredRectangle(Option<quantick_strategy::anchors::AnchoredInstance<DrawingId>>);

/// The window's hosts, owned here.
struct Window {
    actions: LayerActions,
    market: MarketSettingsStore,
    strategies: TabStrategies<DrawingId>,
    paper: TabPaper,
}

impl Window {
    fn new() -> Self {
        Self {
            actions: LayerActions::default(),
            market: MarketSettingsStore::new(MarketSettings::default(), PathBuf::new(), false),
            strategies: TabStrategies::default(),
            paper: TabPaper::new(PaperAccount::with_trades_dir(PathBuf::new())),
        }
    }

    fn hosts(&mut self) -> MenuWindow<'_, PaperAccount> {
        MenuWindow {
            layer_actions: &mut self.actions,
            market: &mut self.market,
            strategies: &mut self.strategies,
            paper: &mut self.paper,
            presets: &NullPresetHost,
            repeat: false,
            now: Instant::now(),
        }
    }

    fn arm(&mut self, pane: u64, rectangle: &mut AnchoredRectangle) {
        let instance = rectangle.0.take().expect("armed once");
        self.strategies.pane_mut(pane).anchors.arm(instance);
    }

    fn strategy(&self, pane: u64, drawing: DrawingId) -> Option<ArmedState> {
        (self.strategies.anchors(pane))
            .and_then(|anchors| anchors.for_drawing(drawing))
            .map(|instance| instance.armed.state().clone())
    }
}

/// Apply `choices` in order, answering the outcomes folded.
fn apply(
    pane: &mut Pane,
    window: &mut Window,
    choices: impl IntoIterator<Item = MenuIntent>,
) -> MenuOutcome {
    let mut folded = MenuOutcome::default();
    for choice in choices {
        let outcome = apply_menu(pane.write(), window.hosts(), choice);
        folded.arm_pointer |= outcome.arm_pointer;
        folded.begin_text_edit |= outcome.begin_text_edit;
        folded.objects = outcome.objects.or(folded.objects);
        folded.missed |= outcome.missed;
    }
    folded
}

#[test]
fn drawing_intents_select_rename_hide_lock_by_id() {
    let (mut pane, id, _) = Pane::with_rectangle();
    let mut window = Window::new();
    apply(
        &mut pane,
        &mut window,
        [
            MenuIntent::SelectDrawing(id),
            MenuIntent::RenameDrawing {
                id,
                name: "range high".to_owned(),
            },
            MenuIntent::SetDrawingHidden { id, hidden: true },
            MenuIntent::SetDrawingLocked { id, locked: true },
        ],
    );
    assert_eq!(pane.drawings.selected(), Some(0));
    assert_eq!(pane.model.selection.get(), Some(id));
    assert_eq!(pane.drawing().name.as_deref(), Some("range high"));
    assert!(pane.drawing().hidden);
    assert!(pane.drawing().locked);
}

#[test]
fn delete_removes_the_drawing_and_the_strategy_riding_it() {
    let (mut pane, id, mut rectangle) = Pane::with_rectangle();
    let mut window = Window::new();
    window.arm(pane.id, &mut rectangle);
    apply(&mut pane, &mut window, [MenuIntent::DeleteDrawing(id)]);
    assert!(pane.drawings.items().is_empty());
    assert_eq!(
        window.strategy(pane.id, id),
        None,
        "the strategy dies with its drawing"
    );
}

#[test]
fn delete_spares_a_locked_drawing() {
    let (mut pane, id, mut rectangle) = Pane::with_rectangle();
    let mut window = Window::new();
    window.arm(pane.id, &mut rectangle);
    apply(
        &mut pane,
        &mut window,
        [
            MenuIntent::SetDrawingLocked { id, locked: true },
            MenuIntent::DeleteDrawing(id),
        ],
    );
    assert_eq!(
        pane.drawings.items().len(),
        1,
        "a locked object never deletes by accident"
    );
    assert!(window.strategy(pane.id, id).is_some());
}

#[test]
fn intents_naming_a_gone_drawing_change_nothing() {
    let (mut pane, id, _) = Pane::with_rectangle();
    let mut window = Window::new();
    assert!(pane.drawings.remove_by_id(id));
    let outcome = apply(
        &mut pane,
        &mut window,
        [
            MenuIntent::SelectDrawing(id),
            MenuIntent::RenameDrawing {
                id,
                name: "ghost".to_owned(),
            },
            MenuIntent::SetDrawingLocked { id, locked: true },
            MenuIntent::SetDrawingHidden { id, hidden: true },
            MenuIntent::DeleteDrawing(id),
            MenuIntent::StrategyAdd(id),
            MenuIntent::StrategyDisarm(id),
            MenuIntent::StrategyRearm(id),
            MenuIntent::StrategyRemove(id),
            MenuIntent::ObjectsAsk(ObjectAction::Delete(id)),
        ],
    );
    assert!(pane.drawings.items().is_empty());
    assert_eq!(pane.drawings.selected(), None);
    assert!(
        window.strategies.pane(pane.id).is_none(),
        "no strategies entry is opened for a ghost"
    );
    assert_eq!(outcome.objects, None);
}

/// Past the model's admission, the owner's own guard: a strategy whose
/// drawing went before the orphan sweep is left alone, not driven.
#[test]
fn strategy_disarm_rearm_remove_skip_a_gone_drawing() {
    let (mut pane, id, mut rectangle) = Pane::with_rectangle();
    let mut window = Window::new();
    window.arm(pane.id, &mut rectangle);
    assert!(pane.drawings.remove_by_id(id));
    for choice in [
        MenuIntent::StrategyDisarm(id),
        MenuIntent::StrategyRearm(id),
        MenuIntent::StrategyRemove(id),
    ] {
        let mut outcome = MenuOutcome::default();
        execute(&mut pane.write(), &mut window.hosts(), choice, &mut outcome);
    }
    assert!(matches!(
        window.strategy(pane.id, id),
        Some(ArmedState::Armed)
    ));
}

#[test]
fn strategy_add_requests_the_popup() {
    let (mut pane, id, _) = Pane::with_rectangle();
    let mut window = Window::new();
    apply(&mut pane, &mut window, [MenuIntent::StrategyAdd(id)]);
    let strategies = window.strategies.pane(pane.id).expect("the add opened it");
    assert_eq!(strategies.popup_request(), Some(id));
}

#[test]
fn strategy_disarm_rearm_remove_drive_the_instance_on_the_drawing() {
    let (mut pane, id, mut rectangle) = Pane::with_rectangle();
    let mut window = Window::new();
    window.arm(pane.id, &mut rectangle);
    apply(&mut pane, &mut window, [MenuIntent::StrategyDisarm(id)]);
    assert!(matches!(
        window.strategy(pane.id, id),
        Some(ArmedState::Disarmed { .. })
    ));
    apply(&mut pane, &mut window, [MenuIntent::StrategyRearm(id)]);
    assert!(matches!(
        window.strategy(pane.id, id),
        Some(ArmedState::Armed)
    ));
    apply(&mut pane, &mut window, [MenuIntent::StrategyRemove(id)]);
    assert_eq!(window.strategy(pane.id, id), None);
}

#[test]
fn layer_intent_is_the_layer_switch() {
    let mut pane = Pane::on("tick:50", flow());
    let mut window = Window::new();
    let (layer, style) = (ChartLayer::PointerPrice, ChartStyle::default());
    let before = pane.layer_read().visible(layer, &style);
    apply(
        &mut pane,
        &mut window,
        [MenuIntent::SetLayerVisible {
            layer,
            visible: !before,
        }],
    );
    assert_eq!(pane.layer_read().visible(layer, &style), !before);
}

#[test]
fn price_inverted_intent_flips_the_price_view() {
    let mut pane = Pane::on("time:5m", None);
    let mut window = Window::new();
    apply(&mut pane, &mut window, [MenuIntent::SetPriceInverted(true)]);
    assert!(pane.price_view.is_inverted());
    apply(
        &mut pane,
        &mut window,
        [MenuIntent::SetPriceInverted(false)],
    );
    assert!(!pane.price_view.is_inverted());
}

/// A switch choice lands on the pane's view by id, the published flip
/// choice as its alias; an id no switch registers is missed and moves nothing.
#[test]
fn pane_switch_intents_land_by_id_and_an_unknown_id_is_missed() {
    let mut pane = Pane::on("time:5m", None);
    let mut window = Window::new();
    let switch = |id: &str, on| MenuIntent::SetPaneSwitch { id: id.into(), on };
    let off = apply(&mut pane, &mut window, [switch("flip_on_drag", false)]);
    assert!(!off.missed && !pane.price_view.flips_on_drag());
    assert!(
        !pane.price_view.is_inverted(),
        "switching the drag flips nothing"
    );
    apply(&mut pane, &mut window, [MenuIntent::SetFlipOnDrag(true)]);
    assert!(pane.price_view.flips_on_drag(), "the alias");
    let unknown = apply(&mut pane, &mut window, [switch("no_such_switch", false)]);
    assert!(
        unknown.missed && pane.price_view.flips_on_drag(),
        "a named call refuses it"
    );
    let word = MenuIntent::SetPaneChoice {
        id: "flip_on_drag".into(),
        value: "off".into(),
    };
    let refused = apply(&mut pane, &mut window, [word]);
    assert!(
        refused.missed && pane.price_view.flips_on_drag(),
        "a choice lands through the same setter, which refuses a word on a switch"
    );
}

/// "Show trades": the scope and a source land on the pane's view, and the
/// menu read back offers what they set.
#[test]
fn trade_scope_and_source_land_on_the_pane_and_read_back() {
    use quantick_chart_interaction::trade_display::TradeScope;
    let mut pane = Pane::on("time:5m", None);
    let mut window = Window::new();
    let source = MenuIntent::SetPaneSwitch {
        id: "trades_broker".into(),
        on: true,
    };
    let outcome = apply(
        &mut pane,
        &mut window,
        [MenuIntent::SetTradeScope(TradeScope::Session), source],
    );
    let trades = pane.price_view.trades();
    assert!(!outcome.missed);
    assert_eq!((trades.scope(), trades.broker), (TradeScope::Session, true));
    let market = MarketSettingsStore::new(MarketSettings::default(), PathBuf::new(), false);
    let style = ChartStyle::default();
    assert_eq!(
        pane.read(false, &market, &style).trades,
        trades,
        "the menu reads it"
    );
}

/// The scope's two switches move together, so only `SetTradeScope` writes
/// them; a named switch call is refused before anything changes.
#[test]
fn the_scope_switches_are_not_set_one_at_a_time() {
    let mut pane = Pane::on("time:5m", None);
    let mut window = Window::new();
    let before = pane.price_view.trades();
    for id in ["trades_shown", "trades_journaled"] {
        let outcome = apply(
            &mut pane,
            &mut window,
            [MenuIntent::SetPaneSwitch {
                id: id.into(),
                on: false,
            }],
        );
        assert!(outcome.missed, "{id} has no switch call");
    }
    assert_eq!(pane.price_view.trades(), before, "nothing moved");
}

#[test]
fn bar_progress_intent_lands_on_layer_actions() {
    let mut pane = Pane::on("time:5m", None);
    let mut window = Window::new();
    apply(&mut pane, &mut window, [MenuIntent::SetBarProgress(false)]);
    assert_eq!(window.actions.bar_progress, Some(false));
}

#[test]
fn autosave_intent_writes_only_with_a_drawings_key() {
    let key = DrawingKey::of_pane("binance", "TESTUSDT".to_owned(), None);
    let mut pane = Pane::on("time:5m", None);
    let mut window = Window::new();
    apply(
        &mut pane,
        &mut window,
        [MenuIntent::SetDrawingAutosave(false)],
    );
    assert!(
        window.market.drawing_autosave(&key),
        "a pane with no key has nowhere to write"
    );
    assert!(!window.market.owes_write());

    pane.drawings_key = Some(key.clone());
    apply(
        &mut pane,
        &mut window,
        [MenuIntent::SetDrawingAutosave(false)],
    );
    assert!(!window.market.drawing_autosave(&key));
}

#[test]
fn lane_window_and_flow_opening_land_on_the_flow_door() {
    let mut pane = Pane::on("tick:50", flow());
    let mut window = Window::new();
    let lane = LaneWindow::Fixed { ms: 60_000 };
    let landed = apply(
        &mut pane,
        &mut window,
        [
            MenuIntent::SetLaneWindow(lane),
            MenuIntent::SetIgnoreFlowOpening(true),
        ],
    );
    assert!(!landed.missed);
    let flow = pane.flow.as_ref().expect("still a flow pane");
    assert_eq!(flow.live_lane_window(), lane);
    assert_eq!(
        flow.lane_window_setting(),
        lane,
        "a menu pick is the setting"
    );
    assert!(flow.ignore_flow_opening());

    // A pane without a tape has no door: the choices land nowhere, and say so.
    let mut bare = Pane::on("time:5m", None);
    let outcome = apply(
        &mut bare,
        &mut window,
        [
            MenuIntent::SetLaneWindow(lane),
            MenuIntent::SetIgnoreFlowOpening(true),
        ],
    );
    assert!(bare.flow.is_none(), "no door is made up");
    assert!(!outcome.arm_pointer && !outcome.begin_text_edit && outcome.objects.is_none());
    assert!(outcome.missed, "a named call refuses it");
    assert_eq!(window.actions.bar_progress, None);
}

#[test]
fn lock_mark_pick_reaches_the_tab_paper() {
    let mut pane = Pane::on("time:5m", None);
    let mut window = Window::new();
    let before = window.paper.account().lock_mark().lock_dashed;
    apply(
        &mut pane,
        &mut window,
        [MenuIntent::LockMark(LockMarkPick::LockDashed(!before))],
    );
    assert_eq!(window.paper.account().lock_mark().lock_dashed, !before);
}

#[test]
fn place_reports_arm_pointer_and_caret() {
    let mut pane = Pane::on("time:5m", None);
    let mut window = Window::new();
    let text = DrawingTool::by_id("text").expect("the text tool is registered");
    let outcome = apply(
        &mut pane,
        &mut window,
        [MenuIntent::Place {
            tool: text.id(),
            point: ChartPoint::at_time(3.0, 100.0, None),
        }],
    );
    assert_eq!(pane.drawings.items().len(), 1);
    assert!(outcome.arm_pointer, "one-shot placing");
    assert!(outcome.begin_text_edit, "a text object wants the caret");

    let unknown = apply(
        &mut pane,
        &mut window,
        [MenuIntent::Place {
            tool: "no-such-tool",
            point: ChartPoint::at_time(3.0, 100.0, None),
        }],
    );
    assert_eq!(
        pane.drawings.items().len(),
        1,
        "an unknown tool places nothing"
    );
    assert!(!unknown.arm_pointer && !unknown.begin_text_edit);
}

/// Select and delete name the row the chrome resolves; eye, lock and front
/// travel as the one by-id edit MCP sends, read off the store when asked.
#[test]
fn objects_ask_names_rows_by_index_and_edits_by_id() {
    let (mut pane, id, _) = Pane::with_rectangle();
    let mut window = Window::new();
    let rows = [
        ("select", ObjectAction::Select(id), Some(0), None, None),
        (
            "hide",
            ObjectAction::ToggleHidden(id),
            None,
            None,
            Some(ObjectEdit::SetHidden(true)),
        ),
        (
            "lock",
            ObjectAction::ToggleLocked(id),
            None,
            None,
            Some(ObjectEdit::SetLocked(true)),
        ),
        (
            "front",
            ObjectAction::BringToFront(id),
            None,
            None,
            Some(ObjectEdit::BringToFront),
        ),
        ("delete", ObjectAction::Delete(id), None, Some(0), None),
    ];
    for (name, action, select, delete, edit) in rows {
        let outcome = apply(&mut pane, &mut window, [MenuIntent::ObjectsAsk(action)]);
        let ask = outcome.objects.unwrap_or_else(|| panic!("{name}: asked"));
        assert_eq!(
            (ask.manager_select, ask.manager_delete, ask.object_edit),
            (select, delete, edit.map(|edit| (id, edit))),
            "{name}"
        );
        assert!(!ask.delete_all, "{name}");
    }
    assert_eq!(pane.drawings.items().len(), 1, "the ask deletes nothing");
    assert!(
        !pane.drawing().hidden && !pane.drawing().locked,
        "the ask edits nothing itself"
    );

    let outcome = apply(
        &mut pane,
        &mut window,
        [MenuIntent::ObjectsAsk(ObjectAction::DeleteAll)],
    );
    assert!(outcome.objects.expect("asked").delete_all);
}

/// The menu's rename, lock and hide land through the edit MCP sends, refusals
/// included: a mark another layout lends this chart is that layout's to lock
/// and stays this chart's to hide and name.
#[test]
fn drawing_edits_take_the_object_edit_and_its_refusals() {
    const LEVELS: LayoutId = LayoutId(1);
    const FLOWS: LayoutId = LayoutId(2);
    let mut pane = Pane::on("tick:50", None);
    let mut window = Window::new();
    let drawings = &mut pane.drawings;
    drawings.set_live_layouts([LEVELS, FLOWS]);
    drawings.set_layout(Some(LEVELS));
    let line = DrawingTool::by_id("horizontal-line").expect("a registered tool");
    let at = ChartPoint::at_time(2.0, 90.0, Some(1_700_000_120_000));
    assert!(drawings.place(line, at));
    let before = drawings.items()[0].clone();
    drawings.items_mut()[0].set_scope(DrawingScope::AllCharts);
    drawings.record_edit_of(0, before);
    assert!(drawings.set_all_windows_at(0, true));
    drawings.set_layout(Some(FLOWS));
    let id = drawings.items()[0].id;
    apply(
        &mut pane,
        &mut window,
        [
            MenuIntent::SetDrawingLocked { id, locked: true },
            MenuIntent::SetDrawingHidden { id, hidden: true },
            MenuIntent::RenameDrawing {
                id,
                name: "lent".to_owned(),
            },
        ],
    );
    assert!(!pane.drawing().locked, "another layout's to lock");
    assert!(pane.drawing().hidden);
    assert_eq!(pane.drawing().name.as_deref(), Some("lent"));
}

#[test]
fn ask_type_intents_write_nothing_and_queue_the_ask() {
    let mut pane = Pane::on("tick:50", flow());
    let mut window = Window::new();
    let layer = ChartLayer::PointerPrice;
    let outcome = apply(
        &mut pane,
        &mut window,
        [
            MenuIntent::OpenFootprintSettings,
            MenuIntent::OpenDiscipline,
            MenuIntent::OpenLayerSettings(layer),
            MenuIntent::ToggleIndicatorHidden(3),
        ],
    );
    assert_eq!(
        pane.model.take_asks(),
        [
            PaneAsk::FootprintSettings,
            PaneAsk::Discipline,
            PaneAsk::LayerTab(layer),
            PaneAsk::HideIndicator(3),
        ]
    );
    assert!(!outcome.arm_pointer && !outcome.begin_text_edit && outcome.objects.is_none());
    assert_eq!(window.actions.bar_progress, None, "no layer action");
}

#[test]
fn header_lights_view_sample_and_window_land_on_the_flow_door() {
    let mut pane = Pane::on("tick:50", flow());
    let mut actions = LayerActions::default();
    let lane = LaneWindow::Fixed { ms: 30_000 };
    for intent in [
        HeaderIntent::SetKey(PanelControl::Lights, true),
        HeaderIntent::SetView(LaneView::TapeOnly),
        HeaderIntent::SetSample(BubbleSample::Tape, 1.5),
        HeaderIntent::SetLaneWindow(lane),
        HeaderIntent::SetKey(PanelControl::Gear, true),
    ] {
        apply_header(pane.write(), &mut actions, intent);
    }
    let flow = pane.flow.as_ref().expect("still a flow pane");
    assert!(flow.settings_panel.lights_on());
    assert_eq!(flow.cached_config().live_lane.view(), LaneView::TapeOnly);
    // The gain has no port method: the header writes the config itself.
    assert_eq!(flow.bubble_display_scale(BubbleScaleTarget::Tape), 1.5);
    assert_eq!(flow.live_lane_window(), lane);
    assert_eq!(
        pane.model.take_asks(),
        [PaneAsk::ToggleFlowSettings],
        "the gear is asked of the window"
    );
}

#[test]
fn header_layer_toggle_is_the_layer_switch() {
    let mut pane = Pane::on("tick:50", flow());
    let mut actions = LayerActions::default();
    let (toggle, style) = (LayerToggle::Footprint, ChartStyle::default());
    let before = pane.layer_read().switched_on(toggle.layer(), &style);
    apply_header(
        pane.write(),
        &mut actions,
        HeaderIntent::SetLayer(toggle, !before),
    );
    assert_eq!(
        pane.layer_read().switched_on(toggle.layer(), &style),
        !before
    );
}

#[test]
fn menu_read_offers_flow_opening_only_on_a_tick_chart_with_active_flow_execution() {
    let market = MarketSettingsStore::new(MarketSettings::default(), PathBuf::new(), false);
    let style = ChartStyle::default();
    let flow = |active| {
        let mut flow = flow().expect("a pane");
        flow.edit_config_for_test(|config| {
            config.volume_dots.tick_bubbles = Some(TickBubbleStyle::at_least(1.0));
            config.show_aggressions = active;
        });
        assert_eq!(flow.flow_execution_active(), active, "the fixture's FLOW");
        flow.set_ignore_flow_opening(true);
        Some(flow)
    };
    let rows = [
        ("tick, active", Pane::on("tick:50", flow(true)), Some(true)),
        ("tick, idle", Pane::on("tick:50", flow(false)), None),
        ("time, active", Pane::on("time:5m", flow(true)), None),
        ("tick, no tape", Pane::on("tick:50", None), None),
    ];
    for (name, pane, expected) in rows {
        let read = pane.read(false, &market, &style);
        assert_eq!(read.flow_opening, expected, "{name}");
        assert_eq!(read.flow_settings, pane.flow.is_some(), "{name}");
    }
}

#[test]
fn menu_read_autosave_defaults_on_without_a_key() {
    let mut market = MarketSettingsStore::new(MarketSettings::default(), PathBuf::new(), false);
    let style = ChartStyle::default();
    let key = DrawingKey::of_pane("binance", "TESTUSDT".to_owned(), None);
    assert!(market.set_drawing_autosave(&key, false, Instant::now()));
    let mut pane = Pane::on("time:5m", None);
    assert!(pane.read(false, &market, &style).drawing_autosave);
    pane.drawings_key = Some(key);
    assert!(!pane.read(false, &market, &style).drawing_autosave);
}

#[test]
fn menu_read_tape_fact_only_when_opened_on_the_tape() {
    let market = MarketSettingsStore::new(MarketSettings::default(), PathBuf::new(), false);
    let style = ChartStyle::default();
    let mut flow = flow().expect("a pane");
    flow.set_live_lane_window(LaneWindow::Fixed { ms: 60_000 });
    flow.navigate_live_lane_window(LaneWindow::Fixed { ms: 10_000 });
    let pane = Pane::on("tick:50", Some(flow));
    assert!(pane.read(false, &market, &style).tape.is_none());
    let tape = pane
        .read(true, &market, &style)
        .tape
        .expect("opened on the tape");
    assert_eq!(tape.window, LaneWindow::Fixed { ms: 10_000 });
    assert_eq!(tape.window_setting, LaneWindow::Fixed { ms: 60_000 });
    assert_eq!(tape.reference_ms, Some(20_000));

    let bare = Pane::on("time:5m", None);
    assert!(
        bare.read(true, &market, &style).tape.is_none(),
        "no tape to read"
    );
}
