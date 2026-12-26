//! The pane menus' facts over a fake pane: the drawing under the press, the
//! places, the layer rows and the axis menus' order.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]

use super::*;
use quantick_chart::state::ChartState;
use quantick_chart_interaction::pane_menu::{BAR_PROGRESS_LABEL, LockMarkFact, lock_mark_entries};
use quantick_drawings::{ChartPoint, DrawingAuthor, PaneKey};
use quantick_engine::bar_registry::BUILTIN_BARS;
use quantick_layers::{LayerRegistry, LayerState};
use quantick_orderflow::HeatmapConfig;
use quantick_session::series::PaneSeries;
use quantick_sources::config::ProviderKind;
use quantick_stores::pane_style::PanePresentation;
use quantick_workspace::layout_document::SavedOrigin;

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
            series: PaneSeries::new(ChartState::new(rule)),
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
            trades: Default::default(),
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

fn labels(entries: &[Entry]) -> Vec<String> {
    entries.iter().map(|entry| entry.label.clone()).collect()
}

#[test]
fn a_column_without_a_menu_row_of_its_own_stays_out_of_the_layer_menu() {
    let mut pane = Pane::new();
    let extended = ChartLayer::ALL
        .into_iter()
        .chain(side_columns::extension_layers());
    pane.layers = LayerState::new(LayerRegistry::new(extended).expect("columns register"));
    let menu = facts(&pane.read(), &Model::default()).layers;
    let listed = |layer: ChartLayer| menu.iter().any(|row| row.layer == layer);
    assert!(listed(ChartLayer::LiveStrip));
    assert!(!side_columns::extension_layers().any(listed));
    // No order-flow pane here, so no column has anything to show.
    let read = pane.layer_read();
    assert!(column_entries(&read, capabilities(), &pane.style, &[]).is_none());
}

#[test]
fn the_drawing_under_the_press_carries_its_strategy_region_until_it_is_gone() {
    let rows = [
        ("rectangle", false, Some(true)),
        ("horizontal-line", false, Some(false)),
        ("rectangle", true, None),
    ];
    for (tool, deleted, region) in rows {
        let mut pane = Pane::new();
        let id = pane.place(tool, DrawingBand::Price);
        let mut model = Model::default();
        model.menu.drawing = Some(id);
        if deleted {
            pane.drawings = Drawings::default();
        }
        let fact = facts(&pane.read(), &model).drawing;
        assert_eq!(
            fact.as_ref().map(|fact| fact.drawing.id),
            region.map(|_| id),
            "{tool}, deleted {deleted}"
        );
        assert_eq!(
            fact.as_ref().map(|fact| fact.strategy_region),
            region,
            "{tool}, deleted {deleted}"
        );
        assert!(
            fact.is_none_or(|fact| fact.strategy.is_none()),
            "{tool}: nothing armed"
        );
    }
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
    let places = facts(&pane.read(), &model).places;
    assert_eq!(
        places.iter().map(|place| place.tool).collect::<Vec<_>>(),
        placing
            .iter()
            .rev()
            .map(|tool| tool.id())
            .collect::<Vec<_>>()
    );
}

#[test]
fn layer_rows_list_the_candles_then_the_tape() {
    let pane = Pane::new();
    let sides: Vec<bool> = facts(&pane.read(), &Model::default())
        .layers
        .iter()
        .map(|row| row.layer.on_tape())
        .collect();
    assert!(
        sides.contains(&true) && sides.contains(&false),
        "both sides listed"
    );
    assert!(sides.is_sorted(), "every candle row before every tape row");
}

/// The order the trader sees is a product decision, so it is written out here
/// and nowhere else: a new axis row edits this one test.
#[test]
fn each_axis_menu_lists_its_entries_in_painted_order() {
    let pane = Pane::new();
    let layers = pane.layer_read();
    let lock = lock_mark_entries(&LockMarkFact {
        lock_heading: "DAY LOCK".to_owned(),
        lock_dashed: false,
        break_even: false,
        break_even_heading: None,
        break_even_dashed: false,
    });
    let price = |lock: Vec<Entry>| {
        let view = quantick_chart::price_view::PriceView::new();
        price_axis_entries(&layers, capabilities(), &pane.style, true, &view, lock)
    };
    let head = [
        BAR_PROGRESS_LABEL,
        "Inverted chart",
        "Price axis",
        "Flip on drag",
    ]
    .map(str::to_owned);
    let tail = ["", ChartLayer::PointerPrice.label()].map(str::to_owned);
    let rows = [
        (
            "price, no lock",
            price(Vec::new()),
            [&head[..], &tail[..]].concat(),
        ),
        (
            "price, a lock standing",
            price(lock.clone()),
            [&head[..], &labels(&lock), &tail[..]].concat(),
        ),
        (
            "time",
            time_axis_entries(&layers, capabilities(), &pane.style),
            vec![ChartLayer::PointerTime.label().to_owned()],
        ),
    ];
    for (axis, entries, expected) in rows {
        assert_eq!(labels(&entries), expected, "{axis}");
    }
}

/// A registered choice reaches the menu as its radio submenu, a switch as
/// its check.
#[test]
fn pane_settings_reach_the_menu_as_checks_and_radio_submenus() {
    use quantick_stores::pane_setting::{FLIP_ON_DRAG, MenuChoice, MenuRow};
    const SIDE: PaneSetting = PaneSetting {
        id: "side",
        menu: Some(MenuRow {
            label: "Side",
            hint: "a test choice",
            choices: &[
                MenuChoice {
                    value: "a",
                    label: "A",
                },
                MenuChoice {
                    value: "b",
                    label: "B",
                },
            ],
        }),
        default: |_| None,
        read: |_| Some("b".into()),
        write: |_, _| None,
    };
    let view = quantick_chart::price_view::PriceView::new();
    let pane = PaneRead {
        view: &view,
        footprint: None,
    };
    let rows: Vec<_> = pane_setting_entries(pane, &[FLIP_ON_DRAG, SIDE]).collect();
    assert!(matches!(rows[0].kind, Kind::Check { .. }), "{:?}", rows[0]);
    let Kind::Submenu(picks) = &rows[1].kind else {
        panic!("{:?}", rows[1])
    };
    assert_eq!(
        (rows.len(), rows[1].label.as_str(), labels(picks)),
        (2, "Side", vec!["A".to_owned(), "B".to_owned()])
    );
}

/// One projection feeds the manager and the submenu: shown objects bottom to
/// top, the band named and amber with its reason when its indicator is gone,
/// and the selection, author and merge origin on the row.
#[test]
fn object_rows_project_band_selection_author_and_origin() {
    let mut pane = Pane::new();
    let level = pane.place("horizontal-line", DrawingBand::Price);
    let cvd = DrawingBand::Indicator(PaneKey {
        kind: "native.cvd".into(),
        ordinal: 0,
    });
    let parked = pane.place("horizontal-line", cvd);
    pane.drawings.select(Some(0));
    let mark = &mut pane.drawings.items_mut()[1];
    mark.author = Some(DrawingAuthor {
        actor_kind: "agent".into(),
        client_name: "fixture".into(),
    });
    mark.origin = Some(SavedOrigin {
        layout: "Levels".into(),
        feed: "binance".into(),
        symbol: "BTCUSDT".into(),
        pane: 0,
        id: None,
        fingerprint: 0,
    });
    let objects = facts(&pane.read(), &Model::default()).objects;
    let rows: Vec<_> = objects
        .iter()
        .map(|row| (row.id, row.index, row.selected, row.band.is_some()))
        .collect();
    assert_eq!(rows, [(level, 0, true, false), (parked, 1, false, true)]);
    let row = &objects[1];
    let band = row.band.as_ref().expect("a parked band names itself");
    assert_eq!(band.label, "not on chart - cvd");
    assert!(band.amber && band.hint.is_some(), "amber, with its reason");
    assert_eq!(row.author.as_deref(), Some("fixture (agent)"));
    assert_eq!(row.origin.as_deref(), Some("from Levels \u{b7} BTCUSDT"));
}
