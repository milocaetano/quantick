use super::*;

/// The invariant the whole feature rests on: a band's drawings are
/// projected through the range its *curve* was drawn with, which is the
/// auto-fit **after** the trader's own zoom. Build the scale from the
/// auto-fit alone and every level leaves its curve the moment that pane
/// is zoomed — the defect this test exists to make impossible.
#[test]
fn a_band_scale_is_the_range_its_curve_was_drawn_with() {
    let mut pane = pane_with_indicator("native.cvd", vec![vec![0.0, 40.0, -20.0]]);
    let auto = (-100.0, 100.0);
    {
        let view = pane
            .indicators
            .visible_panes_mut()
            .next()
            .expect("one pane indicator");
        view.last_auto = Some(auto);
        // The trader drags the pane's own axis.
        view.scale.pan(25.0, auto);
    }
    let areas = test_areas(&pane, TEST_PLOT);
    let bands = crate::bands::BandGeometry {
        auto_range: pane.frame.auto_range,
        price_view: &pane.price_view,
        candles_right: pane.frame.candles_right,
        indicators: &pane.indicators,
        price_label: &pane.price_band_label,
    }
    .bands(&areas);
    let band = bands
        .iter()
        .find(|band| matches!(band.key, DrawingBand::Indicator(_)))
        .expect("the indicator band");
    let resolved = pane
        .indicators
        .visible_panes()
        .next()
        .expect("one pane indicator")
        .scale
        .resolve(auto);
    assert_ne!(resolved, auto, "the fixture has to actually be zoomed");
    assert_eq!(
        band.scale.expect("a drawable band has a scale").range(),
        resolved,
        "the band projects through the range the curve was drawn with"
    );
}

/// One price, one tag. The crosshair is a mode that writes its own price
/// on the axis; while it is armed the compass steps off that half rather
/// than stacking a second chip on the same pixel — and still supplies the
/// time half, which the crosshair has never drawn.
#[test]
fn the_armed_crosshair_keeps_the_price_tag_to_itself() {
    let mut pane = pane_with_timed_bars(200);
    let areas = test_areas(&pane, TEST_PLOT);
    let scale = test_scale();
    let mut discarded = quantick_layers::LayerActions::default();
    // The time half off, so this measures the price half alone.
    pane.set_layer_visible(ChartLayer::PointerTime, false, &mut discarded);
    pane.hover_pos = Some(crate::drawings::px(areas.chart.center()));
    let compass = |pane: &ChartPane, painter: &egui::Painter, chrome: &PaneChrome<'_>| {
        if let Some(decided) = {
            let price_on =
                pane.layer_visible(quantick_layers::ChartLayer::PointerPrice, chrome.style);
            let time_on =
                pane.layer_visible(quantick_layers::ChartLayer::PointerTime, chrome.style);
            let bar = if price_on || time_on {
                pane.hover_pos.and_then(|pointer| {
                    pane.series_read().pointer_bar(
                        &pane.model.viewport,
                        pointer.x,
                        areas.chart.right(),
                        pane.slots(),
                    )
                })
            } else {
                None
            };
            quantick_chart::pointer_compass::PointerCompass::resolve(
                pane.hover_pos.map(|at| [at.x, at.y]),
                crate::scene_painter::flow_rect(areas.chart),
                &scale,
                bar,
                [price_on, time_on],
                chrome.toolrail.tool() == crate::toolrail::Tool::Crosshair || chrome.paper.aiming(),
            )
        } {
            pane.layer_renderers
                .pointer(&mut crate::pane::render_registry::PointerPass {
                    painter,
                    compass: &decided,
                    axis_x: areas.chart.right(),
                    time_strip: areas.time_strip,
                    divider_x: pane.frame.lane_divider_x,
                    tz: chrome.tz,
                });
        }
    };
    let alone = painted_with_tool(&pane, Tool::Pointer, compass);
    assert!(
        alone.contains("Text"),
        "the plain pointer gets the compass's price tag"
    );
    let with_crosshair = painted_with_tool(&pane, Tool::Crosshair, compass);
    assert_eq!(
        with_crosshair, "[]",
        "and the armed crosshair writes it instead, so the compass adds nothing"
    );

    // The armed tool alone decides it, and that is not a shortcut: arming
    // the crosshair turns its layer back on through
    // `PaneLayerWrite::unhide_for_tool`, so "armed but not drawing" is a state
    // the app does not have. A second conjunct testing the layer would
    // read as a condition that can be met and never be false — and the
    // assertion guarding it would pass only by setting the field behind
    // `handle_navigation`'s back, which is how this test used to prove a
    // rule the code did not deliver.
    pane.set_layer_visible(ChartLayer::Crosshair, false, &mut discarded);
    with_chrome(Tool::Crosshair, |chrome| {
        let tool = chrome.toolrail.tool();
        (pane.layer_write()).unhide_for_tool(tool, chrome.style, chrome.layers);
    });
    assert!(
        pane.layer_visible(ChartLayer::Crosshair, &crate::style::ChartStyle::default()),
        "arming the tool brings its layer back, so the compass never sees              an armed crosshair that is not drawing"
    );
}

/// The ProfitChart ask: a horizontal line marks where it is on the price
/// axis, in its own colour, so the level can be read without hunting for
/// where the line meets the gutter. Where the tag sits is the drawings'
/// `axis_levels` decision; this is the pane handing its objects' colours on.
#[test]
fn a_horizontal_level_marks_itself_on_the_price_axis() {
    let mut pane = pane_with_timed_bars(200);
    let scale = test_scale();
    let red = egui::Color32::from_rgb(200, 40, 40);
    for (id, price) in [("horizontal-line", 150.0_f64), ("horizontal-ray", 120.0)] {
        let tool = quantick_drawings::DrawingTool::by_id(id).expect("a registered tool");
        assert!(pane.drawings.place(tool, ChartPoint::at(100.0, price)));
    }
    for item in pane.drawings.items_mut() {
        item.style.set_color32(red);
    }

    let levels = axis_levels_of(&pane, &scale);
    assert_eq!(levels.len(), 2, "one tag per level: {levels:?}");
    for level in &levels {
        assert_eq!(level.color, red, "in the object's own colour");
    }
}

/// Precedence on a shared gutter: live market data over a static
/// annotation.
///
/// The last-price chip and a drawing's level land on the same pixel
/// exactly when price arrives at the level — the moment the level was
/// drawn for — and the one that has to stay legible then is the market's,
/// not the number the trader chose themselves and already knows.
///
/// Asserted on the shapes the pair really emits, in a paint call that
/// draws nothing else: whichever chip goes down last is the one a reader
/// sees, so the order in the shape list *is* the rule.
#[test]
fn the_live_price_is_painted_over_a_level_and_not_under_it() {
    let mut pane = pane_with_timed_bars(60);
    let scale = test_scale();
    // A level at the same price the last-price chip will report, which is
    // the only interesting case: anywhere else they do not overlap.
    let mut bar = pane.closed_bar(59).expect("the newest bar").clone();
    // Mid-range on the fixture's scale, so both chips land inside the
    // gutter the test paints rather than off the top of it.
    let close = 150.0_f64;
    bar.close = rust_decimal::Decimal::from(150);
    let tool = quantick_drawings::DrawingTool::by_id("horizontal-line").expect("a registered tool");
    assert!(pane.drawings.place(tool, ChartPoint::at(30.0, close)));
    // Dark, so `theme::ink_on` gives it the light ink and the two chips
    // are told apart by their text as well as by their fill.
    let level_colour = egui::Color32::from_rgb(0x0B, 0x1B, 0x3A);
    pane.drawings.items_mut()[0].style.set_color32(level_colour);
    let levels = axis_levels_of(&pane, &scale);
    assert_eq!(levels.len(), 1, "one level to be covered or not");

    let painted = painted_with_tool(&pane, Tool::Pointer, |pane, painter, chrome| {
        crate::pane::render_registry::AxisMarksPass {
            painter,
            chart_rect: TEST_PLOT,
            axis_x: TEST_PLOT.right(),
            scale: &scale,
            levels: &levels,
            newest: Some(&bar),
            last_price_visible: pane
                .layer_visible(quantick_layers::ChartLayer::LastPrice, chrome.style),
            progress: None,
            style: chrome.style,
        }
        .paint(pane.layer_renderers);
    });
    let level = painted
        .find(&format!("{level_colour:?}"))
        .expect("the level's chip is on the axis");
    let last_price = painted
        .find(&format!("{:?}", theme::CHIP_INK))
        .expect("the last-price chip's ink is on the axis");
    assert!(
        level < last_price,
        "the annotation goes down first, so the live price is legible over it: {painted}"
    );
}

/// Data honesty on the axis: a mark this chart's data does not back is
/// Data honesty on the axis: a mark this chart's data does not back is
/// painted faded, and its tag is faded with it. A full-strength chip on
/// the gutter would be the axis making a claim the stroke beside it is
/// explicitly not making.
#[test]
fn a_tag_wears_the_same_honesty_fade_its_stroke_does() {
    let mut pane = pane_with_timed_bars(200);
    let scale = test_scale();
    let tool = quantick_drawings::DrawingTool::by_id("horizontal-line").expect("a registered tool");
    assert!(pane.drawings.place(tool, ChartPoint::at(100.0, 150.0)));
    let full = axis_levels_of(&pane, &scale)[0].color;

    // The tab changed the instrument under the mark: the level is real,
    // the price means nothing on the chart it is now over.
    pane.drawings.items_mut()[0].foreign_market = true;
    let faded = axis_levels_of(&pane, &scale)[0].color;
    assert_ne!(faded, full, "the tag says the mark is not backed here");
    assert!(
        faded.a() < full.a(),
        "and says it by fading, not by shouting: {faded:?} vs {full:?}"
    );
    assert_eq!(
        faded,
        crate::drawings::painted_color(&pane.drawings.items()[0]),
        "through the same call the stroke goes through"
    );
}

/// Each axis carries the switch for the mark it wears, because that is
/// where a trader looks for something about that axis.
///
/// Driven through the right-click itself rather than by setting the
/// field: a switch that exists in the code and not in the menu is a
/// switch nobody can reach.
#[test]
fn each_axis_offers_the_half_of_the_compass_it_wears() {
    let ctx = egui::Context::default();
    let mut pane = pane_with_timed_bars(200);
    // One frame to publish the geometry the menus are opened on.
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let areas = test_areas(&pane, TEST_PLOT);

    right_click_menu(&mut pane, &ctx, areas.price_gutter.center());
    assert!(
        pane.context_menu
            .layer_menu_rects
            .iter()
            .any(|(layer, _)| *layer == ChartLayer::PointerPrice),
        "the price axis offers the price half: {:?}",
        pane.context_menu.layer_menu_rects
    );
    assert!(
        pane.context_menu
            .layer_menu_rects
            .iter()
            .all(|(layer, _)| *layer != ChartLayer::PointerTime),
        "and not the other axis's half"
    );

    let strip = split_time_strip(areas.time_strip, pane.frame.lane_divider_x).0;
    right_click_menu(&mut pane, &ctx, strip.center());
    assert!(
        pane.context_menu
            .layer_menu_rects
            .iter()
            .any(|(layer, _)| *layer == ChartLayer::PointerTime),
        "the time axis offers the time half: {:?}",
        pane.context_menu.layer_menu_rects
    );
    assert!(
        pane.context_menu
            .layer_menu_rects
            .iter()
            .all(|(layer, _)| *layer != ChartLayer::PointerPrice),
        "and not the other axis's half"
    );
}

/// Clicking that entry really switches the layer — the checkbox writes
/// the field the painter reads, not a copy beside it.
#[test]
fn the_axis_menu_entry_switches_the_layer_it_names() {
    let ctx = egui::Context::default();
    let mut pane = pane_with_timed_bars(200);
    let style = crate::style::ChartStyle::default();
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let areas = test_areas(&pane, TEST_PLOT);
    assert!(
        pane.layer_visible(ChartLayer::PointerPrice, &style),
        "the fixture opens with the compass on"
    );

    right_click_menu(&mut pane, &ctx, areas.price_gutter.center());
    let checkbox = pane
        .context_menu
        .layer_menu_rects
        .iter()
        .find(|(layer, _)| *layer == ChartLayer::PointerPrice)
        .expect("the price axis offers the switch")
        .1
        .egui()
        .center();
    for pressed in [true, false] {
        let events = vec![
            egui::Event::PointerMoved(checkbox),
            egui::Event::PointerButton {
                pos: checkbox,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            },
        ];
        let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, events);
    }
    assert_eq!(
        pane.core.menu_layers,
        [(ChartLayer::PointerPrice, false)],
        "the click asks the window for the switch, as a call"
    );
}

/// The price axis menu's first row asks the window to switch the market's
/// price-tag progress: the pane keeps no copy of a market setting.
#[test]
fn the_axis_menu_first_row_switches_the_price_tag_progress() {
    let ctx = egui::Context::default();
    let mut pane = pane_with_timed_bars(200);
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let areas = test_areas(&pane, TEST_PLOT);
    right_click_menu(&mut pane, &ctx, areas.price_gutter.center());
    // The rows where the open menu stands now, not where its first frame
    // measured them.
    pane.context_menu.menu_rects.clear();
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let rows = &pane.context_menu.menu_rects;
    let row = |label: &str| {
        rows.iter()
            .find(|(name, _)| *name == label)
            .map(|(_, rect)| rect.egui())
    };
    let checkbox = row("Bar progress on the price tag").expect("the axis offers the switch");
    let first = rows
        .iter()
        .map(|(_, rect)| rect.top)
        .fold(f32::INFINITY, f32::min);
    assert_eq!(checkbox.top(), first, "the first row");
    let mut asked = None;
    for pressed in [true, false] {
        let events = press_at(checkbox.center(), pressed);
        let (_, _, layers) = drive_navigation_asking(&mut pane, &ctx, TEST_PLOT, events);
        asked = layers.bar_progress.or(asked);
    }
    assert_eq!(
        asked,
        Some(false),
        "on by default, so the click turns it off"
    );
}

/// The drawings read the candles through the band's scale, so the band
/// has to carry the chart's orientation: without it a click would anchor
/// at the mirror of the price under the pointer.
#[test]
fn the_price_band_scale_turns_over_with_the_chart() {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());
    pane.frame.auto_range = Some((100.0, 110.0));
    let areas = test_areas(&pane, TEST_PLOT);
    let upright = crate::bands::BandGeometry {
        auto_range: pane.frame.auto_range,
        price_view: &pane.price_view,
        candles_right: pane.frame.candles_right,
        indicators: &pane.indicators,
        price_label: &pane.price_band_label,
    }
    .bands(&areas)[0]
        .scale
        .expect("a range is set");
    assert!(!upright.is_inverted());

    pane.price_view.set_inverted(true);
    let scale = crate::bands::BandGeometry {
        auto_range: pane.frame.auto_range,
        price_view: &pane.price_view,
        candles_right: pane.frame.candles_right,
        indicators: &pane.indicators,
        price_label: &pane.price_band_label,
    }
    .bands(&areas)[0]
        .scale
        .expect("a range is set");
    assert!(scale.is_inverted(), "the band mirrors the candles");
    assert!(
        scale.y(100.0) < scale.y(110.0),
        "low prices ride at the top of the band"
    );
}
