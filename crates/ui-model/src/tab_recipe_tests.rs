//! A recipe landed on a real session tab, on the session's test shell: the
//! canvas it lays, the folds it restores and the switches it puts on each
//! chart, each read back as the recipe the tab then shows.

use super::*;
use quantick_chart::price_view::PriceView;
use quantick_chart::style::ChartStyle;
use quantick_session::pane_layers::PaneLayerRead;
use quantick_session::series::PaneSeries;
use quantick_session::tab::test_support::{TestPane, TestShell, tab_in, test_config};
use quantick_stores::footprint_config::FootprintConfig;
use quantick_workspace::canvas::{CanvasRect, CanvasState};
use quantick_workspace::canvas_layout::PaneIdAllocator;
use quantick_workspace::layout_document::{LayoutBook, LayoutId};

impl PaneRecordRead for TestPane {
    type Flow = quantick_session::tab::test_support::TestFlow;
    fn series(&self) -> &PaneSeries {
        &self.series
    }
    fn layout_id(&self) -> Option<LayoutId> {
        (**self).layout_id()
    }
    fn legend_collapsed(&self) -> bool {
        self.legend_collapsed
    }
    fn layer_read(&self) -> PaneLayerRead<'_, Self::Flow> {
        (**self).layer_read()
    }
    fn price_view(&self) -> &PriceView {
        &self.price_view
    }
}

impl PaneRecordWrite for TestPane {
    fn menu_write(&mut self) -> PaneMenuWrite<'_, Self::Flow> {
        let core = &mut **self;
        PaneMenuWrite {
            layer: quantick_session::pane_layers::PaneLayerWrite {
                pane: core.id,
                layers: &mut core.layers,
                orderflow: core.orderflow.as_mut(),
                state: &core.series.state,
                presentation: &mut core.presentation,
                drawings: &mut core.drawings,
            },
            model: &mut core.model,
            gestures: &mut core.gestures,
            price_view: &mut core.price_view,
            series: core.series.read(&core.spec),
            drawings_key: core.layout.drawings_key.as_ref(),
        }
    }
}

type TestTab = Tab<TestShell>;

/// A flow-only tab on its own scratch directory, as the window opens one.
fn tab(name: &str) -> TestTab {
    let dir = crate::scratch::thread_dir("tab-recipe").join(name);
    let now = quantick_session::tab_core::Now {
        at: std::time::Instant::now(),
        wall_ms: 0,
    };
    tab_in("binance", "BTCUSDT", dir, now)
}

/// `tab` on `layout`, its context charts built the frames after, one per frame.
fn laid(name: &str, layout: CanvasLayout) -> TestTab {
    let mut tab = tab(name);
    tab.set_layout(layout);
    build_pending(&mut tab);
    tab
}

fn build_pending(tab: &mut TestTab) {
    let (config, style) = (test_config(), ChartStyle::default());
    let mut ids = PaneIdAllocator::new();
    for _ in 0..3 {
        tab.apply_pending_layout(0, &config, &style, &mut ids);
    }
}

fn landing() -> RecipeLanding<'static> {
    static WINDOW: std::sync::LazyLock<FootprintConfig> =
        std::sync::LazyLock::new(FootprintConfig::default);
    RecipeLanding {
        window: &WINDOW,
        layers: quantick_layers::ChartLayer::ALL.to_vec(),
        default_interval_ms: 300_000,
    }
}

fn shown(tab: &TestTab) -> WorkspaceRecipe {
    let (style, window) = (ChartStyle::default(), FootprintConfig::default());
    live_recipe(tab, &style, &window, &LayoutBook::default())
}

/// Land `recipe`, then let the panes it asked for stand and put its switches
/// on them, as the book's upkeep does a frame after the canvas.
fn land(tab: &mut TestTab, recipe: &WorkspaceRecipe) {
    apply_recipe_canvas(tab, recipe, &landing(), Vec::new());
    build_pending(tab);
    apply_recipe_switches(tab, recipe, &landing());
}

/// A recipe as a save writes it and a later run reads it.
fn reread(recipe: &WorkspaceRecipe) -> WorkspaceRecipe {
    toml::from_str(&toml::to_string(recipe).expect("a recipe writes")).expect("and reads")
}

/// A recipe saved before the canvas kept folds lands as the fold it reads,
/// and the tab's reading stays put after the panes settle again.
#[test]
fn an_old_folded_recipe_lands_and_reads_clean() {
    type Shape = fn(&mut CanvasState) -> Result<bool, quantick_workspace::canvas::CanvasRefusal>;
    // Case, the save's canvas move, the landed folds, the landed maximized pane.
    let rows: [(&str, Option<Shape>, _, Option<u32>); 4] = [
        ("no canvas", None, (true, false), None),
        ("maximized", Some(|c| c.maximize(1)), (true, false), Some(1)),
        (
            "floated",
            Some(|c| c.float(1, CanvasRect::new(100.0, 100.0, 400.0, 300.0))),
            (false, false),
            None,
        ),
        ("minimized", Some(|c| c.minimize(1)), (false, false), None),
    ];
    for (case, shape, folds, maximized) in rows {
        let source = laid(&format!("old-{case}"), CanvasLayout::TimeAndFlow);
        let mut old = shown(&source);
        let canvas = shape.map(|shape| {
            let preset = quantick_workspace::canvas::presets::preset("time+flow").expect("shipped");
            // As the base saved it: the tree's shares mirror the column split.
            let mut canvas = CanvasState::from_preset_split(preset, old.split_fraction);
            assert_eq!(shape(&mut canvas), Ok(true), "{case}");
            canvas
        });
        (old.canvas, old.context_collapsed, old.flow_collapsed) = (canvas, true, false);
        let old = reread(&old);

        let mut landed = tab(&format!("landed-{case}"));
        land(&mut landed, &old);
        assert_eq!(landed.canvas.folds(), folds, "{case}");
        assert_eq!(landed.canvas.state.maximized(), maximized, "{case}");
        if shape.is_none() {
            assert!(
                landed.canvas.column_painted(),
                "{case}: the column painter's rail"
            );
        }
        // The reading is settled: more frames move nothing. (Whether the book
        // counts it an edit is the book's reading of the layout word, kept in
        // the window's workspace tests.)
        let settled = shown(&landed);
        build_pending(&mut landed);
        assert_eq!(shown(&landed), settled, "{case}: the reading stays put");
    }
}

/// A stacked chart folded in a recipe stays folded through a landing on
/// another tab and back: the canvas holds it as a rail, and the capture
/// still matches the save.
#[test]
fn a_folded_stacked_chart_lands_folded_and_the_capture_matches_the_save() {
    let mut source = laid("stacked-source", CanvasLayout::TimeTimeAndFlow);
    assert_eq!(source.time_panes.len(), 2, "both context charts stand");
    source
        .canvas
        .restore_context_heights(&[0.5, 0.5], &[false, true]);
    let stacked = reread(&shown(&source));
    assert_eq!(stacked.context_panes_collapsed, [false, true]);

    let mut other = laid("stacked-other", CanvasLayout::TimeAndFlow);
    let own = reread(&shown(&other));
    land(&mut other, &own);
    land(&mut other, &stacked);
    let canvas = &other.canvas;
    let slot =
        quantick_workspace::canvas::seat_slot(&canvas.state, &mut canvas.seats.clone(), Some(1))
            .expect("the lower chart");
    assert!(canvas.state.railed().contains(&slot), "the model");
    assert_eq!(
        shown(&other).context_panes_collapsed,
        [false, true],
        "the capture"
    );
    assert!(stacked.holds(&shown(&other)), "the save still holds");
}

/// A recipe naming a bar rule and a layer for the lower of two stacked charts
/// lands both on a one-chart tab whose second chart is built after the canvas,
/// and on a tab still holding that chart; and a one-chart recipe lands back on
/// a tab holding the second chart. No landing reads as an edit.
#[test]
fn a_recipe_lands_every_charts_rule_and_layers_and_reads_clean() {
    let mut own = laid("whole-own", CanvasLayout::TimeAndFlow);
    let one = reread(&shown(&own));
    let mut source = laid("whole-source", CanvasLayout::TimeTimeAndFlow);
    let mut two = shown(&source);
    let lower = &mut two.panes[2];
    lower.bars = Some("renko:20".to_owned());
    let footprint = lower.layers.get("footprint").copied().expect("read");
    lower.layers.insert("footprint".to_owned(), !footprint);
    let two = reread(&two);

    let mut one_chart = tab("whole-one-chart");
    for tab in [&mut one_chart, &mut source] {
        land(tab, &two);
        let live = shown(tab);
        assert!(two.holds(&live), "the tab reads as the recipe");
        assert_eq!(live.panes[2].bars.as_deref(), Some("renko:20"));
        assert_eq!(live.panes[2].layers.get("footprint"), Some(&!footprint));
    }
    // Back on a one-chart workspace, the tab with the second chart built.
    land(&mut source, &one);
    assert!(one.holds(&shown(&source)), "the one-chart recipe holds");
    land(&mut own, &one);
    assert!(one.holds(&shown(&own)));
}

/// A recipe whose indicators are all empty, cut from the sizes the tab reads
/// back, is what the tab shows again after it lands and the panes stand.
#[test]
fn a_blank_recipe_over_the_tabs_own_sizes_reads_clean_after_it_lands() {
    let mut tab = laid("blank", CanvasLayout::TimeTimeAndFlow);
    tab.canvas.split_fraction = 0.37;
    let mut blank = reread(&shown(&tab));
    blank
        .panes
        .iter_mut()
        .for_each(|pane| pane.indicators.clear());
    land(&mut tab, &blank);
    for _ in 0..3 {
        assert!(blank.holds(&shown(&tab)), "a blank recipe reads clean");
        assert_eq!(shown(&tab).split_fraction, blank.split_fraction);
        build_pending(&mut tab);
    }
}
