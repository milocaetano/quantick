// Pane model integration preserves the existing chart behavior.
use super::*;
use quantick_chart_interaction::pane::CanvasHit;

/// Two surfaces that must agree: the tag a trader reads off the axis and
/// the slot a control client reads out of the cursor scope are one answer,
/// because they come through one owner. Written as a test rather than
/// trusted from the diff — the two are computed in different files.
#[test]
fn the_axis_tag_and_the_control_cursor_name_one_bar() {
    let mut pane = pane_with_timed_bars(200);
    let ctx = egui::Context::default();
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let areas = test_areas(&pane, TEST_PLOT);
    pane.frame.bands = crate::bands::BandGeometry {
        auto_range: pane.frame.auto_range,
        price_view: &pane.price_view,
        candles_right: pane.frame.candles_right,
        indicators: &pane.indicators,
        price_label: &pane.price_band_label,
    }
    .bands(&areas);
    let right = pane.frame.candles_right.unwrap_or(areas.chart.right());
    let total = pane.slots();
    // Deliberately in the left half of a candle, the half that used to
    // answer with its neighbour.
    let slot = 140_usize;
    let x = pane.model.viewport.x_center(slot, right, total)
        - pane.model.viewport.candle_width() / 2.0
        + 0.5;
    pane.hover_pos = Some(crate::drawings::px(egui::pos2(x, areas.chart.center().y)));
    let compass = pane
        .series_read()
        .pointer_bar(&pane.model.viewport, x, right, total)
        .expect("the pointer is on a candle");
    let cursor = pane
        .hit_test()
        .control_pointer_hit()
        .expect("and the control plane can see the same pointer");
    assert_eq!(compass.slot, slot);
    assert_eq!(
        cursor.slot,
        Some(compass.slot),
        "the axis and the cursor scope may not name two different bars"
    );
}

/// Lay out `pane`'s bands on [`TEST_PLOT`] the way a drawn frame would,
/// so the price-band hit tests have a band to find.
fn lay_out_bands(pane: &mut ChartPane) -> PlotAreas {
    let areas = test_areas(pane, TEST_PLOT);
    pane.frame.bands = crate::bands::BandGeometry {
        auto_range: pane.frame.auto_range,
        price_view: &pane.price_view,
        candles_right: pane.frame.candles_right,
        indicators: &pane.indicators,
        price_label: &pane.price_band_label,
    }
    .bands(&areas);
    areas
}

/// The candles' canvas ends at the lane divider: the right lane — a book
/// or a heatmap as much as the tape — is not the candles, even inside the
/// price band, so a double click there neither opens the Candles settings
/// nor reads as empty canvas.
#[test]
fn the_bare_candles_end_at_the_lane_divider() {
    let mut pane = pane_with_timed_bars(200);
    let ctx = egui::Context::default();
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let divider = TEST_PLOT.center().x;
    pane.frame.lane_divider_x = Some(divider);
    pane.frame.candles_right = Some(divider);
    let areas = lay_out_bands(&mut pane);
    let y = areas.chart.center().y;
    let hit = pane.hit_test();
    assert_eq!(
        hit.canvas_hit(egui::pos2(divider - 20.0, y)),
        Some(CanvasHit::Empty),
        "left of the divider is the candles' canvas"
    );
    assert_eq!(
        hit.canvas_hit(egui::pos2(divider + 20.0, y)),
        None,
        "right of the divider is the lane, not the candles"
    );
}

/// A pane panned into history at `px_per_bar`, laid out and banded, with
/// the projection its hit tests read through.
fn panned_pane(ctx: &egui::Context, px_per_bar: f32) -> (ChartPane, PlotAreas) {
    let mut pane = pane_with_timed_bars(200);
    // Every fixture bar spans 1..2: on a 0..3 axis it sits mid-band.
    pane.frame.auto_range = Some((0.0, 3.0));
    pane.model.viewport.set_px_per_bar(px_per_bar);
    pane.model.viewport.pan_pixels(4.0 * px_per_bar, 200);
    let _ = drive_navigation(&mut pane, ctx, TEST_PLOT, Vec::new());
    let areas = lay_out_bands(&mut pane);
    assert!(
        !pane.model.viewport.follows_live(),
        "the fixture is in history"
    );
    (pane, areas)
}

/// Where a fixture candle sits a few bars left of the view's right edge:
/// 1.5 is inside every fixture bar's body.
fn on_a_candle(pane: &ChartPane) -> egui::Pos2 {
    let (_, right, total, scale) = pane.hit_test().last_projection().expect("drawn");
    let viewport = &pane.model.viewport;
    let slot = viewport.right_edge_bar(total) as usize - 3;
    egui::pos2(viewport.x_center(slot, right, total), scale.y(1.5))
}

/// The view's spacing and right edge, which a candle double click keeps.
fn view(pane: &ChartPane) -> (f32, f32) {
    let viewport = &pane.model.viewport;
    (viewport.px_per_bar(), viewport.right_edge_bar(pane.slots()))
}

/// On a candle the double click asks for the chart settings and leaves the
/// view exactly where the trader put it: no snap, no zoom.
#[test]
fn a_double_click_on_a_candle_opens_the_chart_settings_and_keeps_the_view() {
    let ctx = egui::Context::default();
    let (mut pane, _) = panned_pane(&ctx, 40.0);
    let before = view(&pane);
    let on_the_candle = on_a_candle(&pane);
    assert_eq!(
        double_click_asking(&mut pane, &ctx, TEST_PLOT, on_the_candle),
        (None, true),
        "a candle double click opens the chart settings"
    );
    assert_eq!(view(&pane), before, "and moves nothing");
    assert!(!pane.model.viewport.follows_live());
}

/// A click off the canvas (the price gutter) and one on a candle right after
/// it are no double click on the chart — no settings, the view where it was.
/// egui 0.29 paired any two clicks inside its delay; 0.34 (#7817) no longer
/// pairs clicks farther apart than `max_click_dist`.
#[test]
fn a_click_off_the_canvas_then_one_on_a_candle_is_no_double_click() {
    let ctx = egui::Context::default();
    let (mut pane, areas) = panned_pane(&ctx, 40.0);
    let before = view(&pane);
    let on_the_candle = on_a_candle(&pane);
    let off_the_canvas = egui::pos2(areas.price_gutter.center().x, on_the_candle.y);
    let mut asked = false;
    for (pos, pressed) in [
        (off_the_canvas, true),
        (off_the_canvas, false),
        (on_the_candle, true),
        (on_the_candle, false),
    ] {
        asked |= drive_navigation_asking(&mut pane, &ctx, TEST_PLOT, press_at(pos, pressed))
            .1
            .contains(&PaneAsk::ChartSettings);
    }
    assert!(
        !ctx.input(|i| i
            .pointer
            .button_double_clicked(egui::PointerButton::Primary)),
        "the toolkit no longer pairs the two clicks"
    );
    assert!(!asked, "no chart settings");
    assert_eq!(view(&pane), before, "and the view stays");
    assert!(!pane.model.viewport.follows_live());
}

/// Well above every fixture candle (1..2) on the 0..3 axis.
fn open_canvas(pane: &ChartPane, areas: &PlotAreas) -> egui::Pos2 {
    let (_, _, _, scale) = pane.hit_test().last_projection().expect("drawn");
    egui::pos2(areas.chart.center().x, scale.y(2.6))
}

/// On empty canvas the double click opens nothing, returns to the live edge
/// at the spacing the trader had and asks the frame to centre the last
/// price; panned back into history, a second one does it again.
#[test]
fn a_double_click_on_empty_canvas_returns_to_live_and_keeps_the_spacing() {
    let ctx = egui::Context::default();
    let (mut pane, areas) = panned_pane(&ctx, 40.0);
    let open_canvas = open_canvas(&pane, &areas);
    for round in ["first", "second"] {
        assert_eq!(
            double_click_asking(&mut pane, &ctx, TEST_PLOT, open_canvas),
            (None, false),
            "the {round} double click opens no dialog"
        );
        assert!(pane.model.viewport.follows_live(), "{round}: back to live");
        assert_eq!(pane.model.viewport.px_per_bar(), 40.0, "{round}: kept");
        assert!(pane.model.take_live_centre(), "{round}: price centred");
        // Back into history, and a second of idle frames: past twice the
        // double-click delay, so the toolkit reads the next pair as no triple.
        pane.model.viewport.pan_pixels(400.0, 200);
        assert!(!pane.model.viewport.follows_live());
        for _ in 0..60 {
            let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
        }
    }
}

/// The third click on open canvas: the double click's return, then the
/// candles twice as wide, the price centred again.
#[test]
fn a_triple_click_on_empty_canvas_also_zooms_the_candles_in() {
    let ctx = egui::Context::default();
    let (mut pane, areas) = panned_pane(&ctx, 20.0);
    let open_canvas = open_canvas(&pane, &areas);
    let mut asked = false;
    for (click, pressed) in [(1, true), (1, false), (2, true), (2, false)] {
        asked |=
            drive_navigation_asking(&mut pane, &ctx, TEST_PLOT, press_at(open_canvas, pressed))
                .1
                .contains(&PaneAsk::ChartSettings);
        if click == 2 && !pressed {
            assert_eq!(pane.model.viewport.px_per_bar(), 20.0, "the double");
            assert!(pane.model.take_live_centre());
        }
    }
    for pressed in [true, false] {
        asked |=
            drive_navigation_asking(&mut pane, &ctx, TEST_PLOT, press_at(open_canvas, pressed))
                .1
                .contains(&PaneAsk::ChartSettings);
    }
    assert!(!asked, "no dialog");
    assert!(pane.model.viewport.follows_live());
    assert_eq!(pane.model.viewport.px_per_bar(), 40.0, "the triple doubles");
    assert!(pane.model.take_live_centre(), "and centres again");
}

/// Two surfaces that must agree: the time strips input hit-tests and the ones
/// paint draws. A lane resized ahead of the strips' input, as the divider's
/// drag does, splits both at the new divider in that same frame.
#[test]
fn input_and_paint_split_the_time_strip_at_one_divider_on_a_resize() {
    let ctx = egui::Context::default();
    let capabilities = quantick_stores::config::FeedCapabilities::none();
    let mut pane = pane_with_timed_bars(200);
    (pane.orderflow.as_mut().expect("a flow pane"))
        .switch_layer(quantick_layers::OrderflowSwitch::Tape, true);
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let _ = pane.lay_out(TEST_PLOT, capabilities);
    let before = pane.frame.lane_divider_x;
    let width = pane.frame.chart_rect.expect("laid out").egui().width();
    pane.orderflow
        .as_mut()
        .unwrap()
        .resize_live_lane(-40.0, width);

    // A fresh context: after a pass egui reads the pass before the last first.
    let ctx = egui::Context::default();
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let hit = |id| ctx.read_response(id).expect("registered").rect;
    let history_hit = hit(pane.interaction_id("time_nav"));
    let lane_hit = hit(egui::Id::unique(("lane_time_nav", pane.id)));
    let _ = pane.lay_out(TEST_PLOT, capabilities);
    assert_ne!(
        pane.frame.lane_divider_x, before,
        "the resize moved the divider"
    );
    let pixels = crate::scene_painter::pixel_rect;
    assert_eq!(Some(pixels(history_hit)), pane.frame.time_strip);
    assert_eq!(Some(pixels(lane_hit)), pane.frame.lane_time_strip);
}
