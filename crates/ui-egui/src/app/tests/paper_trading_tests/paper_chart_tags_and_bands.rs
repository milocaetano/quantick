use super::*;

/// Through the real frame pipeline — real pointer events, the pane's own
/// scale — a click on the ✕ of a working order's chart tag cancels the
/// order. It must never read as a drag on the order's line: the hit-test
/// is geometric at press time, because a cached pixel rect goes stale
/// the moment a live chart autoscales between paint and press.
#[test]
fn clicking_the_chart_tag_close_cancels_the_order() {
    let ctx = egui::Context::default();
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![
            trade(2),
            trade(6),
            trade(10),
            trade(14),
            trade(18),
        ]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    // A resting buy limit in the middle of the backfilled price range,
    // so its line and tag are on screen.
    let price = Decimal::new(1005, 1);
    app.active_tab_mut()
        .paper
        .apply_sim_command_for_tests(quantick_trading::Command::PlaceLimit {
            side: quantick_engine::Side::Buy,
            quantity: Decimal::ONE,
            price,
            bracket: quantick_trading::Bracket::none(),
            cancel_at: None,
            flat_only: false,
        });
    assert_eq!(app.active_tab().paper.working_orders().len(), 1);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);

    let chart = app
        .active_tab()
        .flow_pane
        .frame
        .chart_area
        .expect("the pane laid out")
        .egui();
    let tag_right = app
        .active_tab()
        .flow_pane
        .frame
        .candles_right
        .unwrap_or(chart.right());
    let y = price_y(&app, PaneSide::Flow, 100.5);
    let close = quantick_paper::desk::geometry::close_button_rect(
        tag_right,
        quantick_paper::desk::geometry::clamp_tag_center(y, chart.top(), chart.bottom()),
    )
    .center();
    let close = egui::pos2(close.x, close.y);
    drag_chart(&mut app, &ctx, close, close);
    assert!(
        app.active_tab().paper.working_orders().is_empty(),
        "the click cancelled the order instead of dragging it"
    );
}

/// The same ✕, with a drawing tool armed: the button is the tool's, and
/// it can only be handed out once.
///
/// The armed tool used to return early from the whole navigation pass,
/// which is what kept the paper layer from also seeing the press. Fixing
/// that (audit S2) without gating the paper gesture would mean one click
/// dropping an anchor *and* cancelling a working order.
#[test]
fn an_armed_tool_does_not_also_cancel_the_order_under_the_pointer() {
    let ctx = egui::Context::default();
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![
            trade(2),
            trade(6),
            trade(10),
            trade(14),
            trade(18),
        ]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    let price = Decimal::new(1005, 1);
    app.active_tab_mut()
        .paper
        .apply_sim_command_for_tests(quantick_trading::Command::PlaceLimit {
            side: quantick_engine::Side::Buy,
            quantity: Decimal::ONE,
            price,
            bracket: quantick_trading::Bracket::none(),
            cancel_at: None,
            flat_only: false,
        });
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));

    let chart = app
        .active_tab()
        .flow_pane
        .frame
        .chart_area
        .expect("the pane laid out")
        .egui();
    let tag_right = app
        .active_tab()
        .flow_pane
        .frame
        .candles_right
        .unwrap_or(chart.right());
    let y = price_y(&app, PaneSide::Flow, 100.5);
    let close = quantick_paper::desk::geometry::close_button_rect(
        tag_right,
        quantick_paper::desk::geometry::clamp_tag_center(y, chart.top(), chart.bottom()),
    )
    .center();
    let close = egui::pos2(close.x, close.y);
    drag_chart(&mut app, &ctx, close, close);

    assert_eq!(
        app.active_tab().paper.working_orders().len(),
        1,
        "an armed tool must not hand the same click to the order tag"
    );
}

/// A right button held with no quick range under it — this press lands on
/// the order tag, outside the range's gesture area — keeps nothing from
/// paper: the ✕ still cancels. Only a live range stands the paper layer down.
#[test]
fn a_right_button_with_no_quick_range_leaves_the_close_live() {
    let ctx = egui::Context::default();
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![
            trade(2),
            trade(6),
            trade(10),
            trade(14),
            trade(18),
        ]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    let price = Decimal::new(1005, 1);
    app.active_tab_mut()
        .paper
        .apply_sim_command_for_tests(quantick_trading::Command::PlaceLimit {
            side: quantick_engine::Side::Buy,
            quantity: Decimal::ONE,
            price,
            bracket: quantick_trading::Bracket::none(),
            cancel_at: None,
            flat_only: false,
        });
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);

    let chart = app
        .active_tab()
        .flow_pane
        .frame
        .chart_area
        .expect("the pane laid out")
        .egui();
    let tag_right = app
        .active_tab()
        .flow_pane
        .frame
        .candles_right
        .unwrap_or(chart.right());
    let y = price_y(&app, PaneSide::Flow, 100.5);
    let close = quantick_paper::desk::geometry::close_button_rect(
        tag_right,
        quantick_paper::desk::geometry::clamp_tag_center(y, chart.top(), chart.bottom()),
    )
    .center();
    let close = egui::pos2(close.x, close.y);
    let secondary = |pressed| egui::Event::PointerButton {
        pos: close,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![egui::Event::PointerMoved(close), secondary(true)],
    );
    for pressed in [true, false] {
        run_frame_with_events(&mut app, &ctx, vec![pointer_button(close, pressed)]);
    }
    assert!(
        app.active_tab().paper.working_orders().is_empty(),
        "the close cancels while the right button is still down"
    );
    run_frame_with_events(&mut app, &ctx, vec![secondary(false)]);
}

/// Copying the band copies the bot. A trader who duplicates a region
/// wants it watched the same way; re-typing the form on every copy is a
/// step that only existed because the copy forgot.
///
/// State does not travel with it. The copy starts armed and idle: a
/// cloned `Fired` would hang a second badge on one order, and a cloned
/// spent one-shot would arrive already finished.
#[test]
fn duplicating_a_band_carries_its_armed_strategy_but_not_its_state() {
    let (mut app, _commands) = app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("rectangle")));
    click_chart(&mut app, &ctx, egui::pos2(600.0, 260.0));
    click_chart(&mut app, &ctx, egui::pos2(760.0, 340.0));
    let source = app.active_tab().flow_pane.drawings.items()[0].id;
    // Drawn over history, so it needs the band that runs to the chart's
    // edge before anything can be armed on it — the same refusal a
    // trader meets, and the way they answer it.
    {
        let pane = &mut app.active_tab_mut().flow_pane;
        let index = pane.drawings.index_of(source).expect("drawing lives");
        pane.drawings.items_mut()[index]
            .payload
            .as_any_mut()
            .downcast_mut::<quantick_drawings::RectanglePayload>()
            .expect("a rectangle carries a rectangle payload")
            .extend_right = true;
    }

    let mut form =
        quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Sell);
    form.window = 7;
    form.min_range = "0".to_owned();
    form.alarm = true;
    app.runtime
        .tabs
        .runtime_mut(app.runtime.tabs.active_index())
        .arm_strategy_instance(
            &mut *app.audio.alerts,
            pane::PaneSide::Flow,
            source,
            &form,
            "carry me".to_owned(),
        )
        .expect("the region arms");
    // Select the band again — arming leaves the dialog, not a selection.
    {
        let pane = &mut app.active_tab_mut().flow_pane;
        let index = pane.drawings.index_of(source).expect("drawing lives");
        pane.drawings.select(Some(index));
    }

    run_frame_with_modifiers(
        &mut app,
        &ctx,
        vec![key_press_with(egui::Key::D, egui::Modifiers::COMMAND)],
        egui::Modifiers::COMMAND,
    );

    let pane = &app.active_tab().flow_pane;
    assert_eq!(pane.drawings.items().len(), 2, "the band was duplicated");
    let copy = pane.drawings.items()[1].id;
    assert_ne!(copy, source);
    let anchors = app
        .active_tab()
        .anchors_on(crate::pane::PaneSide::Flow)
        .expect("the pane has held a strategy");
    let carried = anchors
        .for_drawing(copy)
        .expect("the copy carries its own armed instance");
    assert_eq!(carried.preset, "carry me", "same preset, by name");
    assert_eq!(carried.spec, form, "and by every field of the form");
    assert!(
        carried.alarm.is_some(),
        "an alarm the trader switched on travels with it"
    );
    assert_eq!(
        carried.armed.state(),
        &quantick_strategy::ArmedState::Armed,
        "the copy starts watching, carrying none of the original's state"
    );
    assert!(
        anchors.for_drawing(source).is_some(),
        "and the original keeps its own"
    );
}

/// Slot ids are per pane, so the same number means different indicators
/// on the two of them. A removal is mirrored by *layout position*, never
/// by number: with two indicators on every pane, removing the second on
/// the time pane removes the second on the flow pane — whatever numbers
/// either pane gave them.
#[test]
fn removing_a_slot_on_one_pane_removes_its_layout_position_everywhere() {
    let (mut h, _commands) = split_harness(200);

    let point = pane_point(h.state(), PaneSide::Flow);
    click_at(&mut h, point);
    let app = h.state_mut();
    app.apply_toolbar_action(ToolbarAction::AddNative("native.ema"));
    app.apply_toolbar_action(ToolbarAction::AddNative("native.cvd"));
    settle_indicators(app);
    assert_eq!(
        app.runtime.indicators.registry.slot_kinds().len(),
        4,
        "two indicators, mirrored onto two panes"
    );

    let point = pane_point(app, PaneSide::Time(0));
    click_at(&mut h, point);
    let app = h.state_mut();
    let time_cvd = app
        .active_tab()
        .time_pane()
        .expect("time pane")
        .indicators
        .all()[1]
        .slot;

    // Focused on the time pane: remove its second slot.
    app.apply_toolbar_action(ToolbarAction::RemoveIndicator(time_cvd.0));

    assert_eq!(
        app.runtime.indicators.registry.slot_kinds().len(),
        2,
        "one registration per pane went with it"
    );
    for side in [PaneSide::Flow, PaneSide::Time(0)] {
        let pane = app.active_tab().pane(side);
        assert_eq!(
            pane.indicators.all().len(),
            1,
            "one indicator left on {side:?}"
        );
        assert!(
            pane.indicators.all()[0].label().contains("EMA"),
            "and it is the first one, not the removed one, on {side:?}"
        );
    }
}

#[test]
fn drawing_owner_cleanup_undo_nonfocused() {
    drawing_owner_cleanup_case("undo");
}

#[test]
fn drawing_owner_cleanup_redo_nonfocused() {
    drawing_owner_cleanup_case("redo");
}

#[test]
fn drawing_owner_cleanup_delete_all_nonfocused() {
    drawing_owner_cleanup_case("delete_all");
}

/// The Shift aim in one pane of a split is echoed in the other: a faint
/// dotted line at the aimed price mapped through *that* pane's axis. The
/// pane taking paper input is walked first, so whichever side of the split
/// the hand is on, the echo appears and leaves the very frame the aim
/// does. Moves and the exact price mapping are the desk's (`aim_echo`).
#[test]
fn the_aim_is_echoed_in_the_other_pane_of_the_split() {
    let shift = egui::Modifiers {
        shift: true,
        ..Default::default()
    };
    let (mut h, _commands) = split_harness(200);
    for (aimed, other) in [
        (PaneSide::Flow, PaneSide::Time(0)),
        (PaneSide::Time(0), PaneSide::Flow),
    ] {
        let rect = |app: &QuantickApp, side| {
            app.active_tab()
                .pane(side)
                .frame
                .chart_area
                .expect("the pane reported its rect")
                .egui()
        };
        // One echo level on `other`, at the price the hand aims at on `aimed`.
        let assert_echo = |app: &QuantickApp, output: &egui::FullOutput, hand: egui::Pos2| {
            let ys = aim_echo_ys(output, rect(app, other));
            assert!(ys.len() >= 8, "a dotted echo in {other:?}, got {ys:?}");
            assert!(ys.iter().all(|y| y == &ys[0]), "one level, got {ys:?}");
            // Within half a tick: the aim snaps, the hand does not.
            let echoed = price_at_y(app, other, ys[0]);
            let aimed_price = price_at_y(app, aimed, hand.y);
            let tick = f64::try_from(app.active_tab().paper.account().tick_size()).unwrap();
            assert!(
                (echoed - aimed_price).abs() <= tick / 2.0 + 1e-6,
                "{other:?} echoes {echoed}, the hand aims {aimed_price} in {aimed:?} (tick {tick})"
            );
            assert!(
                aim_echo_ys(output, rect(app, aimed)).is_empty(),
                "the aiming pane paints the aim, never its echo"
            );
        };
        // The echo's price chip on `other`'s own gutter: one hollow buy chip
        // beside the echo line (a chip dodges the last-price row by at most
        // its own height), and no solid one an order would wear.
        let assert_chip =
            |app: &QuantickApp, idle: &egui::FullOutput, output: &egui::FullOutput| {
                let solid = |frame| buy_gutter_chip_ys(frame, rect(app, other), false).len();
                assert_eq!(solid(output), solid(idle), "the echo wears no order chip");
                let before = buy_gutter_chip_ys(idle, rect(app, other), true).len();
                let chips = buy_gutter_chip_ys(output, rect(app, other), true);
                assert_eq!(chips.len(), before + 1, "one echo chip on {other:?}");
                let line = aim_echo_ys(output, rect(app, other))[0];
                assert!(
                    chips.iter().any(|y| (y - line).abs() <= 20.0),
                    "the chip sits at the echo's price, {chips:?} vs {line}"
                );
            };
        let point = pane_point(h.state(), aimed) - egui::vec2(0.0, 40.0);
        let idle = move_with(&mut h, point, egui::Modifiers::NONE);
        let app = h.state_mut();
        assert!(
            aim_echo_ys(&idle, rect(app, other)).is_empty(),
            "no aim, no echo in {other:?}"
        );

        let first = move_with(&mut h, point, shift);
        let app = h.state_mut();
        assert_echo(app, &first, point);
        assert_chip(app, &idle, &first);

        let released = move_with(&mut h, point, egui::Modifiers::NONE);
        let app = h.state_mut();
        assert!(
            aim_echo_ys(&released, rect(app, other)).is_empty(),
            "the echo leaves {other:?} the frame the key is let go"
        );
    }
}
