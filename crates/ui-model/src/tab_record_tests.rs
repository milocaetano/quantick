//! The tab record over a fake tab: what it saves, the recipe and signal it
//! reads, the bar rules it puts and what a new tab inherits.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]

use super::*;
use quantick_drawings::{DrawingTool, Drawings};
use quantick_engine::bar_registry::BUILTIN_BARS;
use quantick_layers::LayerState;
use quantick_orderflow::HeatmapConfig;
use quantick_stores::pane_style::PanePresentation;

/// A pane with no tape: the record never reads one.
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
    layers: LayerState,
    presentation: PanePresentation,
    drawings: Drawings<DrawingTool>,
    layout: Option<LayoutId>,
    legend_collapsed: bool,
    price_view: PriceView,
    /// A rule chosen and still being cut.
    cutting: Option<BarConfiguration>,
}
impl PaneRecordRead for Pane {
    type Flow = NoTape;
    fn series(&self) -> &PaneSeries {
        &self.series
    }
    fn chosen_spec(&self) -> BarConfiguration {
        self.cutting.unwrap_or_else(|| *self.series.state.spec())
    }
    fn layout_id(&self) -> Option<LayoutId> {
        self.layout
    }
    fn legend_collapsed(&self) -> bool {
        self.legend_collapsed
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
    fn price_view(&self) -> &PriceView {
        &self.price_view
    }
}

struct Tab {
    flow: Pane,
    context: Vec<Pane>,
    canvas: CanvasState,
    focus: PaneSide,
    panel: OrderFlowPanel,
}
impl TabRuntime for Tab {
    fn feed(&self) -> &str {
        "binance"
    }
    fn symbol(&self) -> &str {
        "BTCUSDT"
    }
    fn close(&mut self) {}
}
impl TabRecordRead for Tab {
    type Pane = Pane;
    fn flow_pane(&self) -> &Pane {
        &self.flow
    }
    fn context_panes(&self) -> &[Pane] {
        &self.context
    }
    fn declared_layout(&self) -> DeclaredLayout {
        DeclaredLayout::TimeTimeAndFlow
    }
    fn canvas_state(&self) -> &CanvasState {
        &self.canvas
    }
    fn split_fraction(&self) -> f32 {
        0.4
    }
    fn context_height_shares(&self) -> Vec<f32> {
        vec![0.6, 0.4]
    }
    fn context_collapsed_slots(&self) -> Vec<bool> {
        vec![false, true]
    }
    fn focused_side(&self) -> PaneSide {
        self.focus
    }
    fn candle_styles(&self) -> Vec<SavedPaneStyle> {
        Vec::new()
    }
    fn orderflow_panel(&self) -> &OrderFlowPanel {
        &self.panel
    }
    fn feed_link(&self) -> (bool, bool) {
        (false, true)
    }
}

fn spec(rule: &str) -> BarConfiguration {
    BUILTIN_BARS.parse(rule).expect("a builtin rule")
}

fn pane(rule: &str, layout: Option<u64>) -> Pane {
    Pane {
        series: PaneSeries::new(quantick_chart::state::ChartState::new(spec(rule))),
        layers: LayerState::default(),
        presentation: PanePresentation::default(),
        drawings: Drawings::default(),
        layout: layout.map(LayoutId),
        legend_collapsed: false,
        price_view: PriceView::new(),
        cutting: None,
    }
}

/// A tab on the two-context-chart layout: flow on `tick:50`, context charts
/// on `time:5m` (layout 3, legend folded) and `time:1h` (not seeded yet).
fn tab() -> Tab {
    let mut top = pane("time:5m", Some(3));
    top.legend_collapsed = true;
    let preset = quantick_workspace::canvas::presets::preset("stack2+flow");
    let mut flow = pane("tick:50", Some(7));
    flow.price_view = PriceView::for_pane(true);
    Tab {
        flow,
        context: vec![top, pane("time:1h", None)],
        canvas: CanvasState::from_preset(preset.expect("a shipped preset")),
        focus: PaneSide::Time(1),
        panel: OrderFlowPanel::default(),
    }
}

#[test]
fn a_tab_saves_every_field_its_panes_and_canvas_hold() {
    let tab = tab();
    let saved = saved_tab_of(&tab);
    let mut expected = SavedTab::new("binance", "BTCUSDT", DeclaredLayout::TimeTimeAndFlow, "");
    expected.flow_bars = tab.flow.series.bar_config();
    let context: Vec<String> = tab.context.iter().map(|p| p.series.bar_config()).collect();
    expected.time_bars = Some(context[0].clone());
    expected.context_bars = context;
    expected.split_fraction = Some(0.4);
    (expected.context_collapsed, expected.flow_collapsed) = tab.canvas.flow_side_folds();
    expected.context_heights = vec![0.6, 0.4];
    expected.context_panes_collapsed = vec![false, true];
    (expected.focus, expected.focus_slot) = (Some(SavedFocus::Time), 1);
    expected.flow_layout = Some(7);
    expected.context_layouts = vec![3, LAYOUT_UNRECORDED];
    expected.time_legend_collapsed = true;
    assert_eq!(saved, expected);
    assert_ne!(
        saved.flow_bars, saved.context_bars[0],
        "each pane records its own rule"
    );
}

#[test]
fn a_tab_with_no_context_pane_saves_no_time_pane() {
    let mut tab = tab();
    tab.context.clear();
    tab.focus = PaneSide::Flow;
    let saved = saved_tab_of(&tab);
    assert_eq!(saved.time_bars, None);
    assert!(saved.context_bars.is_empty() && saved.context_layouts.is_empty());
    assert!(
        !saved.time_legend_collapsed,
        "a pane that never existed was never folded"
    );
    assert_eq!((saved.focus, saved.focus_slot), (Some(SavedFocus::Flow), 0));
}

#[test]
fn a_focus_side_survives_the_file_both_ways() {
    for side in [PaneSide::Flow, PaneSide::Time(0), PaneSide::Time(2)] {
        let (word, slot) = SavedFocus::from_side(side);
        assert_eq!(word.to_side(slot), side, "{side:?}");
    }
}

#[test]
fn the_shown_recipe_is_the_saved_row_with_each_panes_layers() {
    let tab = tab();
    let (style, window) = (ChartStyle::default(), FootprintConfig::default());
    let layouts = LayoutBook::default();
    let recipe = shown_recipe(&tab, &style, &window, &layouts);
    let layers = |pane: &Pane| recipe_layers(pane.layer_read().states(&style));
    let context: Vec<_> = tab.context.iter().map(layers).collect();
    let all = [vec![layers(&tab.flow)], context].concat();
    let mut expected = capture_recipe(&saved_tab_of(&tab), &layouts, &all);
    for index in 0..all.len() {
        expected.set_setting(index, "footprint_style", None, window.style.id().into());
    }
    assert_eq!(recipe, expected, "every pane on its default drag flip");
}

/// A layer switched on one context pane belongs to that pane of the shown
/// recipe, and moves no other pane's.
#[test]
fn a_layer_switched_on_a_context_pane_lands_on_that_pane_of_the_recipe() {
    let (style, window) = (ChartStyle::default(), FootprintConfig::default());
    let layouts = LayoutBook::default();
    let mut tab = tab();
    let before = shown_recipe(&tab, &style, &window, &layouts);
    let pane = &mut tab.context[0].layers;
    let layers = pane.registry().layers().to_vec();
    let moved = layers
        .into_iter()
        .filter(|layer| layer.persisted())
        .find(|layer| {
            let was = pane.requested(*layer);
            matches!(pane.set(*layer, !was), Ok(None))
        });
    let moved = moved.expect("a local layer to switch").id().to_owned();
    let after = shown_recipe(&tab, &style, &window, &layouts);
    let (was, now) = (
        &before.context_panes()[0].layers,
        &after.context_panes()[0].layers,
    );
    assert_ne!(was.get(&moved), now.get(&moved), "that pane's switch moved");
    assert_eq!(after.panes[0], before.panes[0], "the flow pane did not");
    assert_eq!(after.context_panes()[1], before.context_panes()[1]);
}

/// Each pane's drag flip lands on that pane of the recipe, and only there.
#[test]
fn the_shown_recipe_keeps_each_panes_drag_flip() {
    let mut tab = tab();
    tab.flow.price_view.set_flip_on_drag(true);
    tab.context[0].price_view.set_flip_on_drag(false);
    let (style, window) = (ChartStyle::default(), FootprintConfig::default());
    let recipe = shown_recipe(&tab, &style, &window, &LayoutBook::default());
    let flip = |index| {
        recipe
            .setting(index, "flip_on_drag")
            .and_then(|on| on.as_bool())
    };
    let flips: Vec<_> = (0..3).map(flip).collect();
    assert_eq!(
        flips,
        [Some(true), Some(false), None],
        "the default left out"
    );
}

#[test]
fn the_recipe_signal_moves_with_what_the_recipe_reads() {
    let (style, window) = (ChartStyle::default(), FootprintConfig::default());
    let signal = |tab: Option<&Tab>, revision| recipe_signal(tab, revision, &style, &window);
    let base = tab();
    assert_eq!(
        signal(Some(&base), 1),
        signal(Some(&tab()), 1),
        "same tab, same signal"
    );
    let mut rule = tab();
    rule.context[1] = pane("time:4h", None);
    let mut cutting = tab();
    cutting.flow.cutting = Some(spec("tick:100"));
    assert_eq!(saved_tab_of(&cutting).flow_bars, "tick:100", "saved");
    let mut layout = tab();
    layout.flow.layout = Some(LayoutId(8));
    let mut flip = tab();
    flip.context[1].price_view.set_flip_on_drag(false);
    let cases = [
        ("context drag flip", signal(Some(&flip), 1)),
        ("context bar rule", signal(Some(&rule), 1)),
        ("rule still being cut", signal(Some(&cutting), 1)),
        ("flow layout", signal(Some(&layout), 1)),
        ("layouts revision", signal(Some(&base), 2)),
        ("closed tab", signal(None, 1)),
    ];
    for (row, moved) in cases {
        assert_ne!(moved, signal(Some(&base), 1), "{row}");
    }
}

#[test]
fn a_recipe_puts_only_the_rules_that_parse_and_differ() {
    let current = saved_tab_of(&tab());
    let unparsed = quantick_workspace::workspace_recipe::PaneRecipe {
        bars: Some("no-such-rule".to_owned()),
        ..Default::default()
    };
    let recipe = WorkspaceRecipe {
        panes: vec![
            quantick_workspace::workspace_recipe::PaneRecipe {
                bars: Some("volume:100".to_owned()),
                ..Default::default()
            },
            Default::default(),
            unparsed,
        ],
        ..Default::default()
    };
    let mut put = Vec::new();
    put_bar_rules(&current, &recipe, |address, spec| {
        put.push((address, spec));
        Err("refused".into())
    });
    assert_eq!(
        put,
        vec![(0, spec("volume:100"))],
        "a refusal stops nothing"
    );
}

#[test]
fn a_new_tab_takes_the_asked_then_declared_then_active_rule() {
    let active = tab();
    let style = ChartStyle::default();
    let plan = |asked, declared: Option<&str>| {
        let declared = declared.map(spec);
        TabInheritance::plan(&active, asked, || declared, &style, None).spec
    };
    let cases = [
        (
            "asked wins",
            plan(Some(spec("time:1m")), Some("tick:9")),
            "time:1m",
        ),
        ("declared over active", plan(None, Some("tick:9")), "tick:9"),
        ("active flow pane", plan(None, None), "tick:50"),
    ];
    for (row, got, expected) in cases {
        assert_eq!(got, spec(expected), "{row}");
    }
    let mut asked = false;
    let declared = || {
        asked = true;
        None
    };
    TabInheritance::plan(&active, Some(spec("time:1m")), declared, &style, None);
    assert!(
        !asked,
        "an asked rule never consults the feed's declaration"
    );
}

#[test]
fn a_new_tab_takes_the_orientation_layers_and_focused_layout() {
    let mut active = tab();
    active.flow.price_view.set_inverted(true);
    active.context[1].layout = Some(LayoutId(5));
    let style = ChartStyle::default();
    let session = LayoutSession::new(LayoutBook::default());
    let plan = TabInheritance::plan(&active, None, || None, &style, Some(&session));
    assert!(plan.flow_inverted && !plan.time_inverted, "per pane");
    assert_eq!(plan.layers, active.flow.layer_read().states(&style));
    assert_eq!(plan.layout, Some(session.resolve_layout(Some(LayoutId(5)))));
    active.context.clear();
    let plan = TabInheritance::plan(&active, None, || None, &style, None);
    assert!(
        plan.time_inverted,
        "a missing context pane follows the flow chart"
    );
    assert_eq!(plan.layout, None, "no tab to look at, no layout to inherit");
}
