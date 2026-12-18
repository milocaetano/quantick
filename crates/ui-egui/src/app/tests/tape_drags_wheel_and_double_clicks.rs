use super::*;

#[test]
fn the_wheel_over_the_tape_zooms_its_window_and_over_the_candles_the_candles() {
    let (mut h, tape, candles) = tape_split();
    let window = h.state().active_tab().tape().live_lane_window();
    let before = candles_view(h.state());
    wheel(&mut h, tape);
    let zoomed = h.state().active_tab().tape().live_lane_window();
    assert_ne!(zoomed, window, "the wheel over the tape zooms its window");
    assert_eq!(
        candles_view(h.state()),
        before,
        "and leaves the candles alone"
    );

    wheel(&mut h, candles);
    assert_eq!(
        h.state().active_tab().tape().live_lane_window(),
        zoomed,
        "the wheel over the candles never zooms the tape"
    );
    assert!(
        candles_view(h.state()).0 > before.0,
        "it zooms the candles, as it always did"
    );
}

#[test]
fn a_vertical_drag_over_the_tape_takes_manual_y_and_the_candles_follow_the_axis() {
    let (mut h, tape, _) = tape_split();
    let before = candles_view(h.state());
    assert!(h.state().active_tab().flow_pane.price_view.is_auto());
    drag_on(&mut h, tape, tape + egui::vec2(0.0, 90.0));
    h.step();
    let pane = &h.state().active_tab().flow_pane;
    assert!(!pane.price_view.is_auto(), "the shared axis is manual now");
    assert_eq!(candles_view(h.state()), before, "the candles did not pan");
    assert_eq!(h.state().active_tab().tape().tape_end(), TapeEnd::Live);
}

/// Up and down over the candles pans the shared axis too — primary or
/// middle button, one path with the tape's — and never the tape's time.
#[test]
fn a_vertical_drag_over_the_candles_pans_the_shared_axis_and_never_the_tape() {
    let (mut h, _, candles) = tape_split();
    let (before, window) = (
        candles_view(h.state()),
        h.state().active_tab().tape().live_lane_window(),
    );
    let auto = (h.state().active_tab().flow_pane.frame.auto_range).expect("fitted");
    drag_on(&mut h, candles, candles + egui::vec2(0.0, 90.0));
    h.step();
    let pane = &h.state().active_tab().flow_pane;
    assert!(!pane.price_view.is_auto(), "manual Y from the candles");
    let primary = pane.price_view.resolve(auto);
    assert_eq!(
        candles_view(h.state()),
        before,
        "a vertical drag pans no bars"
    );
    let tape = h.state().active_tab().tape();
    assert_eq!(tape.tape_end(), TapeEnd::Live);
    assert_eq!(tape.live_lane_window(), window);

    let middle = |position: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    let end = candles + egui::vec2(0.0, 60.0);
    step_events(
        &mut h,
        vec![egui::Event::PointerMoved(candles), middle(candles, true)],
    );
    step_events(&mut h, vec![egui::Event::PointerMoved(end)]);
    step_events(
        &mut h,
        vec![egui::Event::PointerMoved(end), middle(end, false)],
    );
    let pane = &h.state().active_tab().flow_pane;
    assert_ne!(
        pane.price_view.resolve(auto),
        primary,
        "the middle button pans Y"
    );
    assert_eq!(candles_view(h.state()), before);
    assert_eq!(h.state().active_tab().tape().tape_end(), TapeEnd::Live);
}

/// A horizontal drag moves the tape back in time and leaves the candles
/// where they were; dragging it back past now re-pins it to live, and a
/// double click over the tape returns it to live without changing framing.
#[test]
fn a_horizontal_drag_pans_the_tape_through_time_and_never_the_candles() {
    let (mut h, tape, candles) = tape_split();
    let before = candles_view(h.state());
    drag_on(&mut h, tape, tape + egui::vec2(120.0, 0.0));
    h.step();
    let end = h.state().active_tab().tape().tape_end();
    let TapeEnd::Past { end_ms } = end else {
        panic!("the drag took the tape into the past: {end:?}");
    };
    assert!(end_ms < 41_000, "{end_ms}");
    assert_eq!(candles_view(h.state()), before, "the candles stayed put");
    assert!(h.state().active_tab().flow_pane.price_view.is_auto());

    // The candles' own drag never moves the tape back.
    drag_on(&mut h, candles, candles + egui::vec2(150.0, 0.0));
    h.step();
    assert_eq!(h.state().active_tab().tape().tape_end(), end);
    assert_ne!(candles_view(h.state()), before, "the candles panned");

    drag_on(&mut h, tape, tape - egui::vec2(400.0, 0.0));
    h.step();
    assert_eq!(
        h.state().active_tab().tape().tape_end(),
        TapeEnd::Live,
        "dragged past now, the tape pins to live"
    );

    drag_on(&mut h, tape, tape + egui::vec2(120.0, 60.0));
    h.step();
    assert!(!h.state().active_tab().tape().tape_end().is_live());
    assert!(!h.state().active_tab().flow_pane.price_view.is_auto());
    let manual = h.state().active_tab().flow_pane.price_view.manual_range();
    let candles_before = candles_view(h.state());
    let window = h.state().active_tab().tape().live_lane_window();
    click_at(&mut h, tape);
    click_at(&mut h, tape);
    h.step();
    assert_eq!(h.state().active_tab().tape().tape_end(), TapeEnd::Live);
    assert_eq!(
        h.state().active_tab().flow_pane.price_view.manual_range(),
        manual
    );
    assert_eq!(candles_view(h.state()), candles_before);
    assert_eq!(h.state().active_tab().tape().live_lane_window(), window);
}

/// The middle button pans the side it was pressed on, as the primary drag
/// does: a pan pressed on the candles that crosses the divider never moves
/// the tape, and one pressed on the tape never moves the candles.
#[test]
fn a_middle_drag_pans_the_side_it_was_pressed_on() {
    let (mut h, tape, candles) = tape_split();
    let before = candles_view(h.state());
    middle_drag(&mut h, candles, tape);
    assert_eq!(
        h.state().active_tab().tape().tape_end(),
        TapeEnd::Live,
        "pressed on the candles, the pan never moves the tape"
    );
    let panned = candles_view(h.state());
    assert_ne!(panned, before, "it pans the candles");

    middle_drag(&mut h, tape, candles);
    assert_eq!(
        candles_view(h.state()),
        panned,
        "pressed on the tape, the pan never moves the candles"
    );
}

/// Tape only is the tape across the whole canvas: a double click anywhere
/// on it returns a held tape to live, as over the tape beside the candles;
/// the frame the trader panned then slides back to the last price.
#[test]
fn a_double_click_in_tape_only_returns_the_tape_to_live() {
    let (mut h, tape, _) = tape_split();
    drag_on(&mut h, tape, tape + egui::vec2(120.0, 0.0));
    h.step();
    let held = h.state().active_tab().tape().tape_end();
    assert!(!held.is_live(), "the drag held the tape in the past");
    (h.state_mut().active_tab_mut().tape_mut())
        .switch_layer(quantick_layers::OrderflowSwitch::TapeOnly, true);
    h.step();
    assert!(h.state().active_tab().tape().cached_config().tape_only());
    assert_eq!(h.state().active_tab().tape().tape_end(), held);
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    let auto = pane.frame.auto_range.expect("fitted");
    pane.price_view.pan_screen(40.0, 0.5, auto);
    assert!(!pane.price_view.is_auto());
    let manual = pane.price_view.manual_range();
    let chart = pane.frame.chart_rect.expect("the canvas laid out").egui();
    let at = chart.center() - egui::vec2(chart.width() / 4.0, 0.0);
    let window = h.state().active_tab().tape().live_lane_window();
    let candles_before = candles_view(h.state());
    click_at(&mut h, at);
    click_at(&mut h, at);
    h.step();
    assert_eq!(
        h.state().active_tab().tape().tape_end(),
        TapeEnd::Live,
        "the double click returned the tape to live"
    );
    assert_ne!(
        h.state().active_tab().flow_pane.price_view.manual_range(),
        manual
    );
    assert_eq!(h.state().active_tab().tape().live_lane_window(), window);
    assert_eq!(candles_view(h.state()), candles_before);
}

/// A past end stops where the retained tape begins, never before it.
#[test]
fn a_drag_far_into_the_past_stops_at_the_retained_tape() {
    let (mut h, tape, _) = tape_split();
    for _ in 0..6 {
        drag_on(&mut h, tape, tape + egui::vec2(400.0, 0.0));
        h.step();
    }
    let view = h.state().active_tab().tape();
    let window = view.live_lane_window_ms(h.state().active_tab().flow_pane.series.state.bars());
    let retained = view
        .tape_retained_from_ms()
        .expect("the tape reports retention");
    assert_eq!(retained, RETAINED_FROM, "the first retained print");
    assert_eq!(
        view.tape_end(),
        TapeEnd::Past {
            end_ms: retained + window / 2
        }
    );
}

/// Tape only is the tape across the whole canvas, so it drags like the tape
/// beside the candles: up and down pans the price axis, sideways its time,
/// primary or middle button (trader 2026-09-30: in tape only a click and
/// drag moved nothing).
#[test]
fn a_drag_in_tape_only_pans_the_price_axis_and_the_tapes_time() {
    let (mut h, _, _) = tape_split();
    (h.state_mut().active_tab_mut().tape_mut())
        .switch_layer(quantick_layers::OrderflowSwitch::TapeOnly, true);
    h.step();
    h.step();
    assert!(h.state().active_tab().tape().cached_config().tape_only());
    let chart = (h.state().active_tab().flow_pane.frame.chart_rect)
        .expect("the canvas laid out")
        .egui();
    let at = chart.center();
    let range = |app: &QuantickApp| {
        let pane = &app.active_tab().flow_pane;
        pane.price_view
            .resolve(pane.frame.auto_range.expect("fitted"))
    };
    let before = range(h.state());

    drag_on(&mut h, at, at + egui::vec2(0.0, 90.0));
    h.step();
    assert!(
        !h.state().active_tab().flow_pane.price_view.is_auto(),
        "the vertical drag took manual Y"
    );
    let after = range(h.state());
    assert!(
        after.0 > before.0 && after.1 > before.1,
        "dragging down pans to higher prices: {before:?} -> {after:?}"
    );
    assert_eq!(h.state().active_tab().tape().tape_end(), TapeEnd::Live);

    middle_drag(&mut h, at, at + egui::vec2(0.0, -90.0));
    h.step();
    assert!(
        range(h.state()).1 < after.1,
        "the middle button pans back down"
    );

    drag_on(&mut h, at, at + egui::vec2(120.0, 0.0));
    h.step();
    assert!(
        !h.state().active_tab().tape().tape_end().is_live(),
        "the sideways drag took the tape into the past"
    );
}

/// Up and down over the tape pans the price axis, and the few pixels a hand
/// drifts sideways doing it never take the tape into the past — which is
/// what takes the book off it (`OrderflowView::draw_background`). Trader
/// 2026-09-30: dragging the chart up and down over the tape, the book
/// disappeared and came back now and then.
#[test]
fn a_vertical_drag_that_wobbles_sideways_keeps_the_tape_live() {
    let (mut h, tape, _) = tape_split();
    let before = candles_view(h.state());
    let ends = jittery_vertical_drag(&mut h, tape);
    assert!(
        ends.iter().all(|end| end.is_live()),
        "the sideways wobble moved the tape off live: {ends:?}"
    );
    assert!(
        !h.state().active_tab().flow_pane.price_view.is_auto(),
        "the drag panned the price axis"
    );
    assert_eq!(candles_view(h.state()), before, "and never the candles");
}

/// The same wobble in tape only, where the tape is the whole canvas.
#[test]
fn a_vertical_drag_that_wobbles_sideways_keeps_the_tape_live_in_tape_only() {
    let (mut h, _, _) = tape_split();
    (h.state_mut().active_tab_mut().tape_mut())
        .switch_layer(quantick_layers::OrderflowSwitch::TapeOnly, true);
    h.step();
    h.step();
    assert!(h.state().active_tab().tape().cached_config().tape_only());
    let chart = (h.state().active_tab().flow_pane.frame.chart_rect)
        .expect("the canvas laid out")
        .egui();
    let ends = jittery_vertical_drag(&mut h, chart.center());
    assert!(
        ends.iter().all(|end| end.is_live()),
        "the sideways wobble moved the tape off live: {ends:?}"
    );
    assert!(
        !h.state().active_tab().flow_pane.price_view.is_auto(),
        "the drag panned the price axis"
    );
}

/// A literal double click returns only the clicked side to live, preserving
/// orientation and the tape's zoom: on the tape the manual prices hold; open
/// canvas on the candles' side keeps their spacing and centres the last price.
/// The next vertical gesture must still follow the hand, including on a
/// narrow Tape-only price window.
#[test]
fn double_click_then_vertical_pan_works_on_both_sides_and_orientations() {
    for inverted in [false, true] {
        for (tape_only, on_tape) in [(false, false), (false, true), (true, true)] {
            for middle in [false, true] {
                for dy in [-60.0, 60.0] {
                    let (mut h, tape, candles) = tape_split();
                    for agg_id in 401..=440 {
                        let mut print = trade(agg_id);
                        print.timestamp_ms += 120_000;
                        print.price = Decimal::from(101);
                        (h.state_mut().active_tab_mut())
                            .ingest_live_trade_at(&print, 130_000 + agg_id as i64);
                    }
                    h.state_mut().active_tab_mut().tape_mut().flush_for_test();
                    // The app frame publishes the new market clock used by
                    // set_tape_end; flushing the worker alone leaves it stale.
                    h.step();
                    if tape_only {
                        (h.state_mut().active_tab_mut().tape_mut())
                            .switch_layer(quantick_layers::OrderflowSwitch::TapeOnly, true);
                        h.step();
                        h.step();
                    }
                    let manual = if tape_only {
                        (100.995, 101.005)
                    } else {
                        (90.455, 111.545)
                    };
                    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
                    assert!(pane.price_view.set_manual_range(manual.0, manual.1));
                    pane.price_view.set_inverted(inverted);
                    pane.core.model.viewport.zoom(1.375);
                    pane.core.model.viewport.pan_pixels(64.0, pane.slots());
                    (h.state_mut().active_tab_mut().tape_mut())
                        .set_live_lane_window(quantick_orderflow::LaneWindow::Fixed { ms: 3_000 });
                    (h.state_mut().active_tab_mut().tape_mut())
                        .set_tape_end(TapeEnd::Past { end_ms: 163_000 });
                    h.state_mut().active_tab_mut().tape_mut().flush_for_test();
                    h.step();
                    let candles_before = candles_view(h.state());
                    // Either side keeps the candles' spacing.
                    let candles_px = candles_before.0;
                    let tape_before = h.state().active_tab().tape().tape_end();
                    let window = h.state().active_tab().tape().live_lane_window();
                    assert_eq!(
                        (h.state().active_tab().flow_pane.shown_viewport()).follows_live(),
                        tape_only
                    );
                    assert!(!tape_before.is_live());
                    let at = if tape_only {
                        (h.state().active_tab().flow_pane.frame.chart_rect.unwrap())
                            .egui()
                            .center()
                    } else if on_tape {
                        tape
                    } else {
                        candles
                    };
                    click_at(&mut h, at);
                    click_at(&mut h, at);
                    h.step();
                    // Open canvas, on either side, opens no settings: the drag
                    // below reaches the chart.
                    assert!(!h.state().surfaces.chart_settings.model_state.is_open());
                    h.step();
                    let pane = &h.state().active_tab().flow_pane;
                    if on_tape {
                        assert_eq!(
                            pane.price_view.manual_range(),
                            Some(manual),
                            "the tape's double click preserves exact price framing"
                        );
                    } else {
                        assert_last_price_centred(pane);
                    }
                    assert_eq!(pane.price_view.is_inverted(), inverted);
                    assert_eq!(pane.model.viewport.px_per_bar(), candles_px);
                    assert_eq!(h.state().active_tab().tape().live_lane_window(), window);
                    let expected_tape = if on_tape { TapeEnd::Live } else { tape_before };
                    assert_eq!(h.state().active_tab().tape().tape_end(), expected_tape);
                    if on_tape {
                        assert_eq!(candles_view(h.state()), candles_before);
                        assert_eq!(pane.shown_viewport().follows_live(), tape_only);
                    } else {
                        assert!(pane.model.viewport.follows_live());
                        assert_eq!(
                            pane.model.viewport.right_edge_bar(pane.slots()),
                            pane.slots().saturating_sub(1) as f32
                        );
                    }
                    let auto = pane.frame.auto_range.unwrap();
                    assert_eq!(
                        h.state().active_tab().tape().tape_price_range(),
                        Some((101.0, 101.0)),
                        "the fixture retains only the quiet Tape price"
                    );
                    let height = pane.frame.chart_height;
                    let price = (manual.0 + manual.1) * 0.5;
                    let before_y = pane.price_view.scale(auto, 0.0, height).y(price);
                    if middle {
                        middle_drag(&mut h, at, at + egui::vec2(0.0, dy));
                    } else {
                        drag_on(&mut h, at, at + egui::vec2(0.0, dy));
                    }
                    let pane = &h.state().active_tab().flow_pane;
                    let after_y = pane.price_view.scale(auto, 0.0, height).y(price);
                    assert!(!pane.price_view.is_auto());
                    assert_eq!(pane.price_view.is_inverted(), inverted);
                    assert!(
                        (after_y - before_y - dy).abs() < 1.0,
                        "screen pan {dy}, actual {}, Tape {on_tape}, Tape only {tape_only}, middle {middle}, inverted {inverted}",
                        after_y - before_y
                    );
                    assert_eq!(h.state().active_tab().tape().tape_end(), expected_tape);
                    assert_eq!(h.state().active_tab().tape().live_lane_window(), window);
                    assert_eq!(pane.model.viewport.px_per_bar(), candles_px);
                }
            }
        }
    }
}

#[test]
fn an_empty_canvas_double_click_returns_to_live_at_its_spacing_with_the_last_price_centred() {
    for inverted in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _commands) = app_with_history(200);
        switch_layer(&mut app, ChartLayer::TapeChart, false);
        run_frame(&mut app, &ctx);
        let pane = &mut app.active_tab_mut().flow_pane;
        let manual = (98.25, 104.75);
        assert!(pane.price_view.set_manual_range(manual.0, manual.1));
        pane.price_view.set_inverted(inverted);
        pane.core.model.viewport.set_px_per_bar(23.0);
        pane.core.model.viewport.pan_pixels(120.0, pane.slots());
        run_frame(&mut app, &ctx);
        let pane = &app.active_tab().flow_pane;
        assert!(!pane.core.model.viewport.follows_live());
        let at = pane.frame.chart_rect.unwrap().egui().center();
        click_sized(&mut app, &ctx, TEST_WINDOW, at);
        click_sized(&mut app, &ctx, TEST_WINDOW, at);
        run_frame(&mut app, &ctx);
        let pane = &app.active_tab().flow_pane;
        assert!(pane.model.viewport.follows_live());
        assert_eq!(
            pane.model.viewport.right_edge_bar(pane.slots()),
            pane.slots().saturating_sub(1) as f32
        );
        assert_eq!(pane.model.viewport.px_per_bar(), 23.0, "spacing kept");
        assert_ne!(pane.price_view.manual_range(), Some(manual));
        assert_last_price_centred(pane);
        assert_eq!(pane.price_view.is_inverted(), inverted);
    }
}

/// With the order-flow panel open on its bubble settings, the wheel over the
/// tape still zooms the tape's window and never the candles beside it.
#[test]
fn the_wheel_over_the_tape_zooms_it_with_the_bubble_settings_open() {
    for preset in ["mini index regions", "Crypto default"] {
        wheel_over_the_tape_with_the_bubble_settings_open(preset);
    }
}

/// The panel's "Native tape" switch off leaves the ordinary lane beside the
/// candles: the wheel over it still zooms the lane's window, never the
/// candles, with the bubble settings open.
#[test]
fn the_wheel_over_the_ordinary_lane_zooms_its_window_not_the_candles() {
    let (mut h, _, _) = tape_split();
    open_bubbles(h.state_mut());
    assert!(
        (h.state_mut().active_tab_mut().tape_mut())
            .edit_config(|config| config.live_lane.native_tape = false)
    );
    h.step();
    h.step();
    let config = h.state().active_tab().tape().cached_config();
    assert!(
        config.lane_enabled() && !config.native_tape(),
        "the ordinary lane"
    );
    let pane = &h.state().active_tab().flow_pane;
    let chart = pane.frame.chart_rect.expect("the canvas laid out").egui();
    let divider = pane
        .frame
        .lane_divider_x
        .expect("the lane keeps its divider");
    let lane = egui::pos2((divider + chart.right()) / 2.0, chart.center().y);
    let window = h.state().active_tab().tape().live_lane_window();
    let before = candles_view(h.state());
    wheel(&mut h, lane);
    assert_ne!(
        h.state().active_tab().tape().live_lane_window(),
        window,
        "the wheel over the lane zooms its window"
    );
    assert_eq!(
        candles_view(h.state()),
        before,
        "and leaves the candles alone"
    );
}

/// Held in the past, the tape's time strip offers the candles' "» live"
/// chip; one click is the tape's double click, and the chip leaves with it.
#[test]
fn the_tape_live_chip_returns_a_held_tape_to_live() {
    let (mut h, tape, _) = tape_split();
    let lane_chips = |h: &AppHarness| -> Vec<egui::Rect> {
        let strip = (h.state().active_tab().flow_pane.frame.lane_time_strip)
            .expect("the tape's strip")
            .egui();
        (h.output().shapes.iter())
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == "» live" => {
                    Some(text.visual_bounding_rect())
                }
                _ => None,
            })
            .filter(|chip| strip.contains_rect(*chip))
            .collect()
    };
    assert!(lane_chips(&h).is_empty(), "a live tape offers no chip");
    drag_on(&mut h, tape, tape + egui::vec2(120.0, 0.0));
    h.run_steps(2);
    assert!(!h.state().active_tab().tape().tape_end().is_live());
    let [chip] = lane_chips(&h)[..] else {
        panic!("a held tape offers one chip on its strip");
    };
    click_at(&mut h, chip.center());
    h.run_steps(2);
    assert_eq!(h.state().active_tab().tape().tape_end(), TapeEnd::Live);
    assert!(lane_chips(&h).is_empty(), "back live, the chip is gone");
}
