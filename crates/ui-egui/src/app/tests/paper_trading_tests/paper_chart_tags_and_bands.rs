use super::*;

/// Rest a buy limit in the middle of a backfilled price range, so its line and
/// tag are on screen, and answer where the tag's ✕ is.
fn rest_a_limit(
    app: &mut QuantickApp,
    events: &mpsc::Sender<FeedEvent>,
    ctx: &egui::Context,
) -> egui::Pos2 {
    let prints = [2, 6, 10, 14, 18].map(trade).to_vec();
    events.try_send(FeedEvent::Backfilled(prints)).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    buy_limit(app, 1005);
    run_frame(app, ctx);
    run_frame(app, ctx);
    close_of(app, 100.5).center()
}

/// Rest a buy limit at `tenths` of a point and answer its id.
fn buy_limit(app: &mut QuantickApp, tenths: i64) -> quantick_trading::OrderId {
    buy_limit_at(app, Decimal::new(tenths, 1))
}

fn buy_limit_at(app: &mut QuantickApp, price: Decimal) -> quantick_trading::OrderId {
    let limit = quantick_trading::Command::PlaceLimit {
        side: quantick_engine::Side::Buy,
        quantity: Decimal::ONE,
        price,
        bracket: quantick_trading::Bracket::none(),
        cancel_at: None,
        flat_only: false,
    };
    let paper = &mut app.active_tab_mut().paper;
    paper.apply_sim_command_for_tests(limit);
    paper.working_orders().last().expect("it rests").id
}

/// Where the ✕ of the tag at `price` takes a press on the flow pane.
fn close_of(app: &QuantickApp, price: f64) -> egui::Rect {
    use quantick_paper::desk::geometry::{clamp_tag_center, close_button_rect};
    let pane = &app.active_tab().flow_pane;
    let chart = pane.frame.chart_area.expect("the pane laid out");
    let auto = pane.frame.auto_range.expect("fitted");
    let scale = pane.price_view.scale(auto, chart.top, chart.bottom);
    let plot = crate::scene_painter::flow_rect(chart.egui());
    let candles = plot.with_right(pane.frame.candles_right.unwrap_or(plot.right));
    let band = quantick_session::paper::order_tag_band(candles, plot, Some(&scale));
    let y = clamp_tag_center(scale.y(price), plot.top, plot.bottom);
    let close = close_button_rect(band.right, y);
    let (min, max) = (close.min, close.max);
    egui::Rect::from_min_max(egui::pos2(min.x, min.y), egui::pos2(max.x, max.y))
}

/// Through the real frame pipeline, with the price axis open and with it closed, which
/// moves the tags left: the ✕ takes a click all over where it is painted and nowhere beside
/// it. It cancels its own order and no other, rests none with a ticket armed, and neither
/// scales nor moves the price axis.
#[test]
fn clicking_a_tag_close_cancels_its_order_alone_beside_an_open_and_a_closed_axis() {
    let armed = crate::paper_trading::ArmedPlacement {
        side: quantick_engine::Side::Buy,
        kind: quantick_trading::EntryKind::Limit,
    };
    let ways = [(-0.45, true), (0.45, true), (-0.6, false), (0.6, false)];
    for (open, (across, hits)) in [true, false].into_iter().flat_map(|o| ways.map(|w| (o, w))) {
        let row = format!("open {open}, {across} of the mark from its middle");
        let ctx = egui::Context::default();
        let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
        rest_a_limit(&mut app, &evt_tx, &ctx);
        let gone = app.active_tab().paper.working_orders()[0].id;
        let kept = buy_limit(&mut app, 1002);
        (app.active_tab_mut().flow_pane.price_view).set_axis_open(open);
        run_frame(&mut app, &ctx);
        run_frame(&mut app, &ctx);
        let close = close_of(&app, 100.5);
        let axis = |app: &QuantickApp| {
            let pane = &app.active_tab().flow_pane;
            let (view, frame) = (&pane.price_view, &pane.frame);
            let gutter = frame.price_gutter.expect("drawn");
            (
                view.is_axis_open(),
                view.is_auto(),
                gutter,
                frame.auto_range,
            )
        };
        let before = axis(&app);
        assert_eq!((before.0, before.1), (open, true));

        let onto = vec![egui::Event::PointerMoved(close.center())];
        let mut painted = painted_texts_at(&run_frame_with_events(&mut app, &ctx, onto));
        let drawn = app.active_tab().flow_pane.frame.area.expect("drawn").egui();
        painted.retain(|(text, at)| text == "×" && drawn.contains(*at));
        let on_it = matches!(&painted[..], [(_, at)] if at.distance(close.center()) < 1.5);
        assert!(on_it, "{row}: {painted:?} in {close:?}");

        app.active_tab_mut().paper.desk.armed = hits.then_some(armed);
        let down = if hits { across } else { 0.0 };
        let at = close.center() + close.size() * egui::vec2(across, down);
        click_chart(&mut app, &ctx, at);
        run_frame(&mut app, &ctx);
        let paper = &app.active_tab().paper;
        let resting = Vec::from_iter(paper.working_orders().iter().map(|order| order.id));
        let want = if hits { vec![kept] } else { vec![gone, kept] };
        assert_eq!(resting, want, "{row}");
        assert_eq!(paper.desk.armed.is_some(), hits, "{row}: the ticket");
        assert_eq!(axis(&app), before, "{row}");
    }
}

/// The axis chip and the open tag of a resting order write its price in the
/// market's own decimals, every digit of it, eight of them or four.
#[test]
fn an_order_writes_its_whole_price_on_the_axis_and_in_its_tag() {
    for (decimals, wanted) in [(8, "0.00001010"), (4, "0.1010")] {
        let ctx = egui::Context::default();
        let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
        let print = |id: u64| {
            let mut print = trade(id);
            print.price = Decimal::new(1001 + i64::try_from(id).unwrap(), decimals);
            print
        };
        let prints = [2, 6, 10, 14, 18].map(print).to_vec();
        evt_tx.try_send(FeedEvent::Backfilled(prints)).unwrap();
        let tab_id = app.runtime.tabs.active_id();
        app.active_tab_mut().drain_feed(tab_id);
        let price = Decimal::new(1010, decimals);
        buy_limit_at(&mut app, price);
        run_frame(&mut app, &ctx);
        run_frame(&mut app, &ctx);
        let onto = close_of(
            &app,
            rust_decimal::prelude::ToPrimitive::to_f64(&price).unwrap(),
        )
        .center();
        let onto = vec![egui::Event::PointerMoved(onto)];
        let texts = painted_text(&run_frame_with_events(&mut app, &ctx, onto));
        assert!(texts.iter().any(|text| text == wanted), "{texts:?}");
        let tag = format!("BUY LMT 1 @ {wanted}");
        assert!(texts.iter().any(|text| text.ends_with(&tag)), "{texts:?}");
    }
}

/// A fill that leaves an average between two ticks does not move the plot,
/// with the axis open or closed: the tag writes the average whole, and an open axis
/// writes it at the market's decimals, clear of the last price; a closed one writes
/// no price beside the tag.
#[test]
fn a_fractional_average_stands_on_the_axis_at_tick_and_whole_in_its_tag() {
    for open in [true, false] {
        let ctx = egui::Context::default();
        let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
        let print = |id: u64, price: i64| {
            let mut print = trade(id);
            print.price = Decimal::from(price);
            print
        };
        let prints = [(2, 179_500), (3, 180_100), (4, 179_805)].map(|(id, at)| print(id, at));
        evt_tx
            .try_send(FeedEvent::Backfilled(prints.to_vec()))
            .unwrap();
        let tab_id = app.runtime.tabs.active_id();
        app.active_tab_mut().drain_feed(tab_id);
        (app.active_tab_mut().flow_pane.price_view).set_axis_open(open);
        run_frame(&mut app, &ctx);
        run_frame(&mut app, &ctx);
        let plot = |app: &QuantickApp| app.active_tab().flow_pane.frame.chart_area.expect("drawn");
        let flat = plot(&app).egui();
        for (id, price) in [(5, 179_805), (6, 179_810)] {
            let paper = &mut app.active_tab_mut().paper;
            paper.market(quantick_engine::Side::Buy);
            paper.on_trade(&print(id, price));
        }
        run_frame(&mut app, &ctx);
        let output = run_frame(&mut app, &ctx);
        assert_eq!(plot(&app).egui(), flat, "open {open}");
        let texts = painted_texts_at(&output);
        let find = |wanted: &str| {
            let at = texts.iter().position(|(text, _)| text == wanted);
            at.unwrap_or_else(|| panic!("open {open}: no {wanted:?} in {texts:?}"))
        };
        let tag = texts[find("SIM LONG 2 @ 179807.5")].1;
        if !open {
            assert!(texts.iter().all(|(text, _)| text != "179808"), "{texts:?}");
            continue;
        }
        let chip = find("179808");
        let at = texts[chip].1;
        assert!(tag.x < at.x - 100.0);
        for (other, (text, centre)) in texts.iter().enumerate() {
            let off = *centre - at;
            let clear =
                other == chip || text.is_empty() || off.x.abs() > 40.0 || off.y.abs() > 10.0;
            assert!(clear, "open {open}: {text:?} touches the chip");
        }
    }
}

/// Open or closed, the axis's tags and the corner button share no pixel, whatever row the
/// pointer is on; with the ticket armed a click on the button maximizes, a second restores
/// and neither rests an order; a click on the cancel mark of an order at the plot's foot
/// cancels it and leaves the chart its size.
#[test]
fn the_corner_button_shares_no_pixel_with_a_tag_beside_a_closed_axis() {
    use quantick_workspace::canvas::{PaneKind, PaneMode};
    for open in [true, false] {
        let (mut app, _cmd_rx) = app_with_history(50);
        let ctx = egui::Context::default();
        let view = &mut app.active_tab_mut().flow_pane.price_view;
        view.set_axis_open(open);
        assert!(view.set_manual_range(98.995, 102.0));
        for _ in 0..3 {
            run_frame(&mut app, &ctx);
        }
        let panes = app.active_tab().canvas.state.panes();
        let slot = panes
            .iter()
            .find(|pane| pane.1 == PaneKind::Flow)
            .unwrap()
            .0;
        let id = format!("pane_corner.{slot}");
        let frame = &app.active_tab().flow_pane.frame;
        let area = frame.area.unwrap().egui();
        let plot = frame.chart_area.unwrap().egui();
        for up in 0..40 {
            let at = egui::pos2(plot.center().x, plot.bottom() - up as f32);
            let onto = vec![egui::Event::PointerMoved(at)];
            run_frame_with_events(&mut app, &ctx, onto);
            let out = run_frame(&mut app, &ctx);
            let button = drawn(&app, &id).unwrap_or_else(|| panic!("{open} {up}: no button"));
            assert_eq!(button.max, area.max, "{open}: the corner");
            for shape in &out.shapes {
                let seen = shape
                    .shape
                    .visual_bounding_rect()
                    .intersect(shape.clip_rect);
                let near = button.intersect(seen);
                let words = match &shape.shape {
                    egui::Shape::Text(text) => text.galley.text().parse::<f64>().is_ok(),
                    // Whole inside the button is its own plate.
                    egui::Shape::Rect(_) if button.contains_rect(seen) => false,
                    egui::Shape::Rect(_) => seen.height() < 40.0 && seen.width() < 120.0,
                    _ => false,
                };
                assert!(
                    !words || !near.is_positive(),
                    "{open} {up}: {seen:?} {button:?}"
                );
            }
        }

        let orders = |app: &QuantickApp| app.active_tab().paper.working_orders().len();
        let mode = |app: &QuantickApp| app.active_tab().canvas.state.mode(slot);
        let (side, kind) = (
            quantick_engine::Side::Buy,
            quantick_trading::EntryKind::Limit,
        );
        let paper = &mut app.active_tab_mut().paper;
        paper.arm_for_tests(side, kind);
        for (click, after) in [
            ("maximize", PaneMode::Maximized),
            ("restore", PaneMode::Docked),
        ] {
            let area = app.active_tab().flow_pane.frame.area.unwrap().egui();
            let onto = vec![egui::Event::PointerMoved(area.center())];
            run_frame_with_events(&mut app, &ctx, onto);
            run_frame(&mut app, &ctx);
            let button = drawn(&app, &id).unwrap_or_else(|| panic!("open {open}: {click}"));
            click_chart(&mut app, &ctx, button.center());
            for _ in 0..30 {
                run_frame(&mut app, &ctx);
            }
            assert_eq!(
                (orders(&app), mode(&app)),
                (0, Some(after)),
                "open {open}: {click} with the ticket armed"
            );
        }

        app.active_tab_mut().paper.desk.armed = None;
        buy_limit(&mut app, 990);
        run_frame(&mut app, &ctx);
        let cancel = close_of(&app, 99.0);
        assert!((plot.bottom() - cancel.bottom()).abs() < 1.0, "{cancel:?}");
        let over = vec![egui::Event::PointerMoved(cancel.center())];
        run_frame_with_events(&mut app, &ctx, over);
        let button = drawn(&app, &id);
        assert!(
            button.is_none_or(|button| !button.intersects(cancel)),
            "open {open}: the button covers the cancel mark"
        );
        for _ in 0..30 {
            run_frame(&mut app, &ctx);
        }
        click_chart(&mut app, &ctx, cancel.center());
        run_frame(&mut app, &ctx);
        assert_eq!(
            (orders(&app), mode(&app)),
            (0, Some(PaneMode::Docked)),
            "open {open}: the cancel mark at the plot's foot"
        );
    }
}

/// The same ✕, with a drawing tool armed: the button is the tool's, so one click
/// never drops an anchor *and* cancels a working order (audit S2).
#[test]
fn an_armed_tool_does_not_also_cancel_the_order_under_the_pointer() {
    let ctx = egui::Context::default();
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    let close = rest_a_limit(&mut app, &evt_tx, &ctx);
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));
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
    let close = rest_a_limit(&mut app, &evt_tx, &ctx);
    let secondary = |pressed| secondary_button(close, pressed);
    let press = vec![egui::Event::PointerMoved(close), secondary(true)];
    run_frame_with_events(&mut app, &ctx, press);
    for pressed in [true, false] {
        run_frame_with_events(&mut app, &ctx, vec![pointer_button(close, pressed)]);
    }
    assert!(
        app.active_tab().paper.working_orders().is_empty(),
        "the close cancels while the right button is still down"
    );
    run_frame_with_events(&mut app, &ctx, vec![secondary(false)]);
}

/// Copying the band copies the bot, its form included, but not its state: the
/// copy starts armed and idle, with no badge and no spent one-shot.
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
    // Over history, only a band that runs to the chart's edge can be armed.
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
    // The default clip would open the real audio device.
    app.audio.alerts = Box::new(quantick_shell_runtime::audio::RecordingAlerts::default());
    let active = app.runtime.tabs.active_index();
    (app.runtime.tabs.runtime_mut(active))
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

    let command = egui::Modifiers::COMMAND;
    let copy = vec![key_press_with(egui::Key::D, command)];
    run_frame_with_modifiers(&mut app, &ctx, copy, command);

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

/// Slot ids are per pane, so a removal is mirrored by *layout position*, never
/// by number: removing the second on the time pane removes the flow pane's second.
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
    let time_pane = app.active_tab().pane(PaneSide::Time(0));
    let time_cvd = time_pane.indicators.all()[1].slot;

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
            let area = app.active_tab().pane(side).frame.chart_area;
            area.expect("the pane reported its rect").egui()
        };
        // One echo level on `other`, at the price the hand aims at on `aimed`.
        let assert_echo = |app: &QuantickApp, output: &egui::FullOutput, hand: egui::Pos2| {
            let ys = aim_echo_ys(output, rect(app, other));
            assert!(ys.len() >= 8, "a dotted echo in {other:?}, got {ys:?}");
            assert!(ys.iter().all(|y| y == &ys[0]), "one level, got {ys:?}");
            // Within half a tick: the aim snaps, the hand does not.
            let echoed = price_at_y(app, other, ys[0]);
            let aimed_price = price_at_y(app, aimed, hand.y);
            let tick = f64::try_from(app.active_tab().paper.account().tick()).unwrap();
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
