use super::*;

/// Criterion 1, the pane's own targets: a double click on an open pane's
/// header asks for that indicator's settings, and the pane body still
/// means what it always did.
///
/// This is the binding the geometry tests could not reach — a rect
/// registered before the pan gesture instead of after, or a `clicked()`
/// written where `double_clicked()` was meant, would leave every other
/// test green and the gesture dead.
#[test]
fn a_double_click_on_a_pane_header_asks_for_that_indicators_settings() {
    let ctx = egui::Context::default();
    let mut pane = pane_with_indicator("native.cvd", vec![vec![0.0, 40.0, -20.0]]);
    // One frame to lay the pane out, so the header rect is real.
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let areas = test_areas(&pane, TEST_PLOT);
    let slot = areas.indicator_panes.first().copied().expect("one pane");
    assert!(!slot.collapsed, "the fixture pane has room for its curve");
    let header = pane_header_rect(slot.rect, slot.collapsed, slot.header_height);
    let expected = pane.indicators.all()[0].slot;

    assert_eq!(
        double_click_at(&mut pane, &ctx, TEST_PLOT, header.center()),
        Some(expected),
        "the header is the pane's handle into its settings"
    );

    // The body below it keeps its own meaning: a double click there resets
    // that pane's scale and asks for no dialog.
    let body = egui::pos2(slot.rect.center().x, slot.rect.bottom() - 8.0);
    assert_eq!(
        double_click_at(&mut pane, &ctx, TEST_PLOT, body),
        None,
        "the header took the gesture from the body, not the whole band"
    );
}

/// The fourth target, and the one that needed a behaviour change to exist:
/// a double click on a collapsed pane's strip.
///
/// The two clicks straddle a change of geometry — the first expands the
/// pane, so the second arrives at a strip that is no longer there. Before
/// this, that second click collapsed the pane again, which made
/// double-clicking a collapsed strip expand it and put it back: a gesture
/// that did nothing at all. The pane now stays open and its settings are
/// what the second click asks for.
///
/// The single click is untouched, and this asserts that too — a collapsed
/// pane still opens on one click, and an open one still closes.
#[test]
fn a_double_click_on_a_collapsed_strip_opens_it_and_asks_for_its_settings() {
    let ctx = egui::Context::default();
    let mut pane = pane_with_indicator("native.cvd", vec![vec![0.0, 40.0]]);
    pane.indicators
        .visible_panes_mut()
        .next()
        .expect("one pane")
        .sizing = PaneSizing::Collapsed;
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let strip = test_areas(&pane, TEST_PLOT)
        .indicator_panes
        .first()
        .copied()
        .expect("one pane");
    assert!(strip.collapsed, "the fixture pane is collapsed by hand");
    let expected = pane.indicators.all()[0].slot;

    assert_eq!(
        double_click_at(&mut pane, &ctx, TEST_PLOT, strip.rect.center()),
        Some(expected),
        "the strip asks for the settings of the pane it belongs to"
    );
    assert!(
        !matches!(pane.indicators.all()[0].sizing, PaneSizing::Collapsed),
        "and leaves it open rather than putting it back, which is what \
             made this gesture a no-op"
    );

    // The single click either way is exactly what it was.
    let mut plain = pane_with_indicator("native.cvd", vec![vec![0.0, 40.0]]);
    plain
        .indicators
        .visible_panes_mut()
        .next()
        .expect("one pane")
        .sizing = PaneSizing::Collapsed;
    let _ = drive_navigation(&mut plain, &ctx, TEST_PLOT, Vec::new());
    let band = test_areas(&plain, TEST_PLOT)
        .indicator_panes
        .first()
        .copied()
        .expect("one pane");
    single_click_at(&mut plain, &ctx, TEST_PLOT, band.rect.center());
    assert!(
        !matches!(plain.indicators.all()[0].sizing, PaneSizing::Collapsed),
        "one click still opens a collapsed pane"
    );
    let open = test_areas(&plain, TEST_PLOT)
        .indicator_panes
        .first()
        .copied()
        .expect("one pane");
    let chevron = pane_disclosure_rect(open.rect, open.collapsed).center();
    single_click_at(&mut plain, &ctx, TEST_PLOT, chevron);
    assert!(
        matches!(plain.indicators.all()[0].sizing, PaneSizing::Collapsed),
        "and one click on the chevron still closes an open one"
    );
}

/// And on the candles: a double click on an overlay's own line asks for
/// that overlay, while one in open chart still snaps back to the live edge
/// and asks for nothing.
///
/// `IndicatorViews::overlay_plot_at` is tested at its owner; this is the wiring around
/// it — that the chart's double click consults it at all, and that it does
/// not swallow the gesture everywhere else.
#[test]
fn a_double_click_on_an_overlays_line_asks_for_that_overlay() {
    let ctx = egui::Context::default();
    let mut pane = pane_with_overlay(vec![50.0; 8]);
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let expected = pane.indicators.all()[0].slot;
    let (chart, right, total, scale) = pane
        .hit_test()
        .last_projection()
        .expect("a drawn projection");
    let (start, _) = pane.model.viewport.visible_range(chart.width(), total);
    let on_the_line = egui::pos2(
        pane.model.viewport.x_center(start + 1, right, total),
        scale.y(50.0),
    );

    assert_eq!(
        double_click_at(&mut pane, &ctx, TEST_PLOT, on_the_line),
        Some(expected),
        "pointing at a curve and double clicking is asking about the curve"
    );

    let open_chart = on_the_line
        + egui::vec2(
            0.0,
            quantick_chart::indicator_views::PLOT_PICK_TOLERANCE_PX * 10.0,
        );
    assert_eq!(
        double_click_at(&mut pane, &ctx, TEST_PLOT, open_chart),
        None,
        "open chart still means the viewport"
    );
}

#[test]
fn volume_body_double_click_opens_settings_but_between_columns_does_not() {
    use quantick_indicators::Indicator;
    let ctx = egui::Context::default();
    let mut pane = pane_with_overlay(vec![20.0; 8]);
    let slot = pane.indicators.all()[0].slot;
    let view = pane.indicators.view_mut(slot).unwrap();
    view.kind = std::sync::Arc::from("native.volume");
    view.descriptor = quantick_indicators::native::Volume::default()
        .descriptor()
        .clone();
    view.columns = vec![vec![20.0; 8], vec![f64::NAN; 8], vec![f64::NAN; 8]];
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let (chart, right, total, _) = pane.hit_test().last_projection().unwrap();
    let x = pane.model.viewport.x_center(2, right, total);
    let body = egui::pos2(x, chart.bottom() - chart.height() * 0.125);
    assert_eq!(
        double_click_at(&mut pane, &ctx, TEST_PLOT, body),
        Some(slot)
    );
    let next = pane.model.viewport.x_center(3, right, total);
    let gap = egui::pos2((x + next) / 2.0, chart.bottom() - chart.height() * 0.25);
    assert_eq!(double_click_at(&mut pane, &ctx, TEST_PLOT, gap), None);
}
