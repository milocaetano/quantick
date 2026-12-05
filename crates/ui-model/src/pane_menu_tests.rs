//! The pane menus' facts over a fake pane: the drawing under the press, the
//! places, the layer rows and the axis menus' order.

use super::*;
use quantick_chart::state::ChartState;
use quantick_chart_interaction::pane_menu::LayerFact;
use quantick_drawings::ChartPoint;
use quantick_engine::bar_registry::BUILTIN_BARS;
use quantick_layers::LayerState;
use quantick_orderflow::HeatmapConfig;
use quantick_session::series::PaneSeries;
use quantick_sources::config::ProviderKind;
use quantick_stores::pane_style::PanePresentation;

/// A pane with no tape: these menus never read one.
struct NoTape;
impl FlowLayers for NoTape {
    fn config(&self) -> &HeatmapConfig {
        unreachable!("a test pane has no tape")
    }
    fn edit_config(&mut self, _: &mut dyn FnMut(&mut HeatmapConfig)) -> bool {
        false
    }
}

struct Pane {
    series: PaneSeries,
    spec: quantick_chart::state::SpecSelector,
    layers: LayerState,
    presentation: PanePresentation,
    drawings: Drawings<DrawingTool>,
    indicators: IndicatorViews,
    style: ChartStyle,
}

impl Pane {
    fn new() -> Self {
        let rule = BUILTIN_BARS.parse("time:5m").expect("a builtin rule");
        Self {
            series: PaneSeries::new(ChartState::new(rule.clone())),
            spec: quantick_chart::state::SpecSelector::new(rule),
            layers: LayerState::default(),
            presentation: PanePresentation::default(),
            drawings: Drawings::default(),
            indicators: IndicatorViews::new(),
            style: ChartStyle::default(),
        }
    }
    fn layer_read(&self) -> PaneLayerRead<'_, NoTape> {
        PaneLayerRead {
            layers: &self.layers,
            orderflow: None,
            state: &self.series.state,
            footprint: &self.presentation.footprint,
            style: &self.presentation.candles,
            drawings: &self.drawings,
        }
    }
    fn read(&self) -> PaneMenuRead<'_, NoTape> {
        PaneMenuRead {
            drawing_autosave: true,
            drawings: &self.drawings,
            indicators: &self.indicators,
            strategies: None,
            series: self.series.read(&self.spec),
            layers: self.layer_read(),
            capabilities: capabilities(),
            style: &self.style,
            flow_opening: None,
            flow_settings: false,
            tape: None,
        }
    }
    fn place(&mut self, tool_id: &str, band: DrawingBand) -> DrawingId {
        let tool = DrawingTool::by_id(tool_id).expect("a registered tool");
        let clicks =
            [(1.0, 10.0), (4.0, 12.0)].map(|(bar, price)| ChartPoint::at_time(bar, price, None));
        assert!(
            clicks
                .into_iter()
                .any(|point| self.drawings.place_on(tool, &band, point)),
            "{tool_id} places within two clicks"
        );
        self.drawings.items().last().expect("the placed drawing").id
    }
}

fn capabilities() -> FeedCapabilities {
    ProviderKind::Binance.capabilities()
}

fn labels(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.label.as_str()).collect()
}

#[test]
fn the_drawing_under_the_press_carries_its_label_and_strategy_region() {
    let mut pane = Pane::new();
    let rows = [
        ("rectangle", DrawingBand::Price, true),
        ("horizontal-line", DrawingBand::Price, false),
    ];
    for (tool, band, region) in rows {
        let id = pane.place(tool, band);
        let mut model = Model::default();
        model.menu.drawing = Some(id);
        let facts = facts(&pane.read(), &model, Vec::new());
        let index = pane.drawings.index_of(id).expect("placed");
        let fact = facts.drawing.expect("the press's drawing");
        assert_eq!(fact.drawing.id, id, "{tool}");
        assert_eq!(
            fact.label,
            pane.drawings.items()[index].display_label(index),
            "{tool}"
        );
        assert_eq!(fact.strategy_region, region, "{tool}");
        assert!(fact.strategy.is_none(), "{tool}: nothing armed");
    }
}

#[test]
fn a_drawing_gone_under_the_menu_leaves_no_drawing_fact() {
    let mut pane = Pane::new();
    let id = pane.place("rectangle", DrawingBand::Price);
    let mut model = Model::default();
    model.menu.drawing = Some(id);
    pane.drawings = Drawings::default();
    assert!(facts(&pane.read(), &model, Vec::new()).drawing.is_none());
}

#[test]
fn places_keep_the_press_order_and_drop_tools_without_a_menu_entry() {
    let pane = Pane::new();
    let placing: Vec<_> = DRAWING_TOOLS
        .into_iter()
        .filter(|tool| tool.context_menu_label().is_some())
        .collect();
    assert!(!placing.is_empty(), "some tool places from the menu");
    let silent = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.context_menu_label().is_none())
        .expect("some tool has no menu entry");
    let point = ChartPoint::at_time(1.0, 10.0, None);
    let mut model = Model::default();
    model.menu.places = placing
        .iter()
        .rev()
        .chain([&silent])
        .map(|tool| (tool.id(), point))
        .collect();
    let places = facts(&pane.read(), &model, Vec::new()).places;
    assert_eq!(
        places.iter().map(|place| place.tool).collect::<Vec<_>>(),
        placing
            .iter()
            .rev()
            .map(|tool| tool.id())
            .collect::<Vec<_>>()
    );
    for (place, tool) in places.iter().zip(placing.iter().rev()) {
        assert_eq!(Some(place.label), tool.context_menu_label());
        assert_eq!(place.hint, tool.hover_text());
    }
}

#[test]
fn layer_rows_list_the_candles_then_the_tape_in_registry_order() {
    let pane = Pane::new();
    let rows: Vec<ChartLayer> = facts(&pane.read(), &Model::default(), Vec::new())
        .layers
        .iter()
        .map(|row| row.layer)
        .collect();
    let registry = pane.layers.registry().layers();
    let expected: Vec<ChartLayer> = registry
        .iter()
        .copied()
        .filter(|layer| !layer.on_tape())
        .chain(registry.iter().copied().filter(|layer| layer.on_tape()))
        .collect();
    assert_eq!(rows, expected);
}

#[test]
fn the_price_axis_lists_progress_inverted_lock_then_the_pointer_switch() {
    let pane = Pane::new();
    let lock = time_axis_entries(&pane.layer_read(), capabilities(), &pane.style);
    let entries = price_axis_entries(
        &pane.layer_read(),
        capabilities(),
        &pane.style,
        true,
        false,
        lock,
    );
    assert_eq!(
        labels(&entries),
        [
            quantick_chart_interaction::pane_menu::BAR_PROGRESS_LABEL,
            "Inverted chart",
            ChartLayer::PointerTime.label(),
            "",
            ChartLayer::PointerPrice.label(),
        ]
    );
    assert!(matches!(entries[3].kind, Kind::Separator));
    assert!(matches!(
        entries[4].trace,
        Trace::Layer(ChartLayer::PointerPrice)
    ));
}

#[test]
fn the_time_axis_lists_only_the_pointer_switch() {
    let pane = Pane::new();
    let entries = time_axis_entries(&pane.layer_read(), capabilities(), &pane.style);
    let row: LayerFact =
        pane.layer_read()
            .row(ChartLayer::PointerTime, capabilities(), &pane.style);
    assert_eq!(labels(&entries), [ChartLayer::PointerTime.label()]);
    assert!(matches!(
        entries[0].kind,
        Kind::Check { checked, .. } if checked == row.visible
    ));
}
