use super::*;

/// The indicator band's own grammar on the window: dragging a pane's top edge
/// up grows that pane, a double click on the edge hands the height back to the
/// automatic layout, and the corner disclosure puts one pane away until the
/// same control brings it back.
#[test]
fn the_indicator_band_divider_and_disclosure_size_open_and_close_one_pane() {
    let ctx = egui::Context::default();
    let (mut app, _cmd_rx) = app_with_full_pane_band(&ctx, TEST_WINDOW);
    let height = |app: &QuantickApp| pane_slots(app)[0].rect.height();
    let automatic = height(&app);
    let edge = pane_slots(&app)[0].rect.center_top();
    let up = egui::vec2(0.0, 60.0);
    drag_sized(&mut app, &ctx, TEST_WINDOW, edge, edge - up);
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    let dragged = height(&app);
    assert!(
        dragged > automatic + 1.0,
        "dragging the edge up grows the pane: {automatic} -> {dragged}"
    );

    let edge = pane_slots(&app)[0].rect.center_top();
    click_sized(&mut app, &ctx, TEST_WINDOW, edge);
    click_sized(&mut app, &ctx, TEST_WINDOW, edge);
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    assert!(
        (height(&app) - automatic).abs() < 1.0,
        "and a double click hands it back: {} vs {automatic}",
        height(&app)
    );

    assert!(
        pane_slots(&app).iter().all(|pane| !pane.collapsed),
        "the roomy window starts with every pane open"
    );
    let corner = crate::indicators::pane_disclosure_rect(pane_slots(&app)[0].rect, false);
    click_sized(&mut app, &ctx, TEST_WINDOW, corner.center());
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    // A second frame: room is not what keeps a hand-closed pane shut.
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    let slots = pane_slots(&app);
    assert!(slots[0].collapsed, "the open disclosure puts the pane away");
    assert!(!slots[1].collapsed, "and only that pane");

    click_sized(&mut app, &ctx, TEST_WINDOW, slots[0].rect.center());
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    assert!(
        !pane_slots(&app)[0].collapsed,
        "and the same control brings it back"
    );
}

/// A pane body is a piece of the chart: a drag pans that pane's own scale and
/// the shared time axis, once however many panes are stacked, and a double
/// click hands the pane back to auto-fit.
#[test]
fn a_pane_body_drag_pans_that_pane_and_time_once_and_a_double_click_refits() {
    let ctx = egui::Context::default();
    let mut travelled = Vec::new();
    for panes in [1_usize, 3] {
        let (mut app, _cmd_rx) = app_with_history(200);
        let slots: Vec<_> = (0..panes)
            .map(|index| {
                let values = (0..200).map(f64::from).collect();
                add_pane_indicator(&mut app, &format!("pane{index}"), values)
            })
            .collect();
        run_frame(&mut app, &ctx); // the frame that fits each pane and records it

        let body = pane_body(&app, 0);
        let (lo, hi) = pane_range(&app, slots[0]);
        let before = right_edge(&app);
        let to = body.center() + egui::vec2(40.0, 30.0);
        drag_chart(&mut app, &ctx, body.center(), to);
        travelled.push(right_edge(&app) - before);
        if panes == 1 {
            continue;
        }

        let (dragged, other) = (slots[0], slots[1]);
        let (panned_lo, panned_hi) = pane_range(&app, dragged);
        assert!(
            ((panned_hi - panned_lo) - (hi - lo)).abs() < 1e-6,
            "a pan moves the window without resizing it: {lo}..{hi} -> {panned_lo}..{panned_hi}"
        );
        assert!(
            panned_lo > lo,
            "the candles' direction: pull the content down and the window climbs ({lo} -> {panned_lo})"
        );
        // Not the neighbour's range: panning time refits every pane on auto.
        assert!(pane_is_auto(&app, other), "one pane, one scale");
        assert!(!pane_is_auto(&app, dragged), "the dragged one took control");
        assert!(
            app.active_tab().flow_pane.pv().is_auto(),
            "and the candles' own price scale is not a pane's to move"
        );

        click_chart(&mut app, &ctx, body.center());
        click_chart(&mut app, &ctx, body.center());
        run_frame(&mut app, &ctx);
        assert!(
            pane_is_auto(&app, dragged),
            "a double click gives it back to the values"
        );
    }

    assert!(
        (travelled[0] - travelled[1]).abs() < 1e-4,
        "one pane and three must pan time by the same amount: {travelled:?}"
    );
    assert!(travelled[0].abs() > f32::EPSILON, "and time did pan");
}

/// Every axis scales only its own chart. A pane prints its own numbers in the
/// gutter beside it; a drag or the wheel there zooms that pane alone, the
/// range it was given holds through a recompute until a double click refits
/// it; the candles' gutter never reaches down into a pane; and in the split
/// the time pane's own strip zooms the time pane and not the flow pane.
#[test]
fn each_axis_scales_only_its_own_pane_by_drag_and_wheel() {
    let (mut app, _cmd_rx) = app_with_history(200);
    let ctx = egui::Context::default();
    // Values well away from the test's 95..115 price range, so a label can
    // only have come from the pane's own axis.
    let below = (0..200).map(|row| f64::from(row) - 200.0).collect();
    let flow = add_pane_indicator(&mut app, "cvd", below);
    let above = (0..200).map(|row| f64::from(row) * 1000.0).collect();
    let other = add_pane_indicator(&mut app, "delta", above);
    let texts = painted_text(&run_frame(&mut app, &ctx));
    let pane_labels = texts.iter().filter(|text| {
        text.parse::<f64>()
            .is_ok_and(|value| (-200.0..=-1.0).contains(&value))
    });
    assert!(
        pane_labels.count() >= 3,
        "the pane's own round numbers read as a scale: {texts:?}"
    );
    assert!(
        has_price_axis(&texts),
        "and the candles keep theirs: {texts:?}"
    );

    let gutter = pane_gutter(&app, 0);
    let (lo, hi) = pane_range(&app, flow);
    let untouched = pane_range(&app, other);
    let down = egui::vec2(0.0, 60.0);
    drag_chart(&mut app, &ctx, gutter.center(), gutter.center() - down);
    let held = pane_range(&app, flow);
    assert!(
        held.1 - held.0 < hi - lo,
        "a gutter drag up compresses the pane: {lo}..{hi} -> {held:?}"
    );
    assert!(
        (f64::midpoint(held.0, held.1) - f64::midpoint(lo, hi)).abs() < 1e-6,
        "and stretches around the middle rather than sliding the pane"
    );
    assert_eq!(pane_range(&app, other), untouched, "one pane, one scale");
    assert!(
        app.active_tab().flow_pane.pv().is_auto(),
        "the candles never felt it: their gutter ends where they do"
    );

    // The indicator recomputes ten times bigger: auto-fit would jump, a
    // range the user set does not.
    let bigger = (0..200).map(|row| f64::from(row) * 10.0).collect();
    rebuild_pane_indicator(&mut app, flow, "cvd", bigger);
    run_frame(&mut app, &ctx);
    assert_eq!(pane_range(&app, flow), held, "the range the user set holds");
    click_chart(&mut app, &ctx, gutter.center());
    click_chart(&mut app, &ctx, gutter.center());
    run_frame(&mut app, &ctx);
    assert!(pane_is_auto(&app, flow), "a double click refits the pane");
    let refitted = pane_range(&app, flow);
    assert!(
        refitted.1 > held.1,
        "to the values that arrived meanwhile: {refitted:?} vs {held:?}"
    );

    let over = pane_gutter(&app, 0).center();
    run_frame_with_events(&mut app, &ctx, wheel_at(over, 120.0));
    let wheeled = pane_range(&app, flow);
    assert!(
        wheeled.1 - wheeled.0 < refitted.1 - refitted.0,
        "scrolling up over the gutter zooms the pane in: {refitted:?} -> {wheeled:?}"
    );
    assert!(
        app.active_tab().flow_pane.pv().is_auto(),
        "the candles kept auto-fitting"
    );

    let price_gutter = (app.active_tab().flow_pane.frame.price_gutter).expect("drawn");
    let price_gutter = price_gutter.egui();
    let untouched = pane_range(&app, other);
    let from = price_gutter.center();
    drag_chart(&mut app, &ctx, from, from - down);
    assert!(
        !app.active_tab().flow_pane.pv().is_auto(),
        "the candles took the drag on their own gutter"
    );
    assert_eq!(pane_range(&app, flow), wheeled, "and no pane felt it");
    assert_eq!(pane_range(&app, other), untouched);
    assert!(pane_is_auto(&app, other));
    // The flip itself is `price_view`'s; the window builds the flow pane
    // with it off.
    assert!(!app.active_tab().flow_pane.pv().flips_on_drag());
    // Turned over with "Flip on drag" on, the gutter mirrors: a drag down,
    // which stretches the upright candles' span, now compresses it.
    let span = |app: &QuantickApp| {
        let view = app.active_tab().flow_pane.pv();
        let (lo, hi) = view.manual_range().expect("the drag took manual control");
        hi - lo
    };
    let upright = span(&app);
    let view = app.active_tab_mut().flow_pane.pv_mut();
    view.set_inverted(true);
    assert!(view.set_flip_on_drag(true));
    run_frame(&mut app, &ctx);
    drag_chart(&mut app, &ctx, from, from + down);
    assert!(
        span(&app) < upright,
        "inverted, a drag down compresses the candles: {upright} -> {}",
        span(&app)
    );

    // One frame builds the time pane, the next lays it out.
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    let time_pane = app.active_tab().time_pane();
    let strip = time_pane
        .expect("the split has a time pane")
        .frame
        .time_strip;
    let strip = strip.expect("laid out by the frames above").egui();
    let before_time = time_zoom(&app);
    let before_flow = app.active_tab().flow_pane.model.viewport.px_per_bar();
    // Stretch first, squeeze back: both directions are proven from wherever
    // the pane's zoom opens.
    let stretch = egui::vec2(120.0, 0.0);
    drag_chart(&mut app, &ctx, strip.center(), strip.center() + stretch);
    let stretched = time_zoom(&app);
    assert!(
        stretched > before_time,
        "the time pane's own strip stretches it: {stretched} vs {before_time}"
    );
    drag_chart(&mut app, &ctx, strip.center(), strip.center() - stretch);
    assert!(
        time_zoom(&app) < stretched,
        "and squeezes: {} vs {stretched}",
        time_zoom(&app)
    );
    assert!(
        (app.active_tab().flow_pane.model.viewport.px_per_bar() - before_flow).abs() < f32::EPSILON,
        "and the flow pane beside it never moved"
    );
}

/// A right click on the price gutter the draw published opens the axis's
/// own menu, whose "Price axis" row closes the axis. The grid's numbers then
/// show only while the pointer is where the axis is grabbed. Beside the strip an
/// armed click places nothing and its drag scales or pans; a double click opens it.
/// Where the scripted hooks (`QUANTICK_CONTEXT_MENU=axis|time`)
/// land on the published strips is `quantick_ui_model::harness`'s
/// `the_axis_and_time_hooks_land_on_their_published_strips`.
#[test]
fn the_axis_menu_closes_the_price_axis_and_its_edge_scales_and_reopens_it() {
    let (mut app, _cmd_rx) = app_with_history(50);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    let gutter = app.active_tab().flow_pane.frame.price_gutter;
    let gutter = gutter.expect("the draw published the gutter").egui();
    let target = gutter.center();
    let onto = egui::Event::PointerMoved(target);
    let press = vec![onto, secondary_button(target, true)];
    run_frame_with_events(&mut app, &ctx, press);
    run_frame_with_events(&mut app, &ctx, vec![secondary_button(target, false)]);
    // The menu is an egui Area: it lays out on the frame after the click
    // that opened it, so the settled frame is the one to read.
    let menu = run_frame(&mut app, &ctx);
    let row = crate::paint_test_support::painted_text_center(&menu, "Price axis");
    let areas = |app: &QuantickApp| {
        let frame = &app.active_tab().flow_pane.frame;
        [frame.chart_area, frame.price_gutter].map(|at| at.expect("drawn").egui())
    };
    let [chart, open] = areas(&app);
    click_chart(&mut app, &ctx, row.expect("the axis menu is on screen"));
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    let [wide, strip] = areas(&app);
    let closed = quantick_chart::price_tag::CLOSED_GUTTER_PX;
    assert!((strip.width() - closed).abs() < 0.01, "{strip:?}");
    assert!((wide.width() - chart.width() - open.width() + closed).abs() < 0.01);
    let frame = &app.active_tab().flow_pane.frame;
    let chip = (frame
        .last_price
        .as_ref()
        .and_then(|last| last.chip.as_ref()))
    .expect("the last price left the plot");
    assert!(chip.bounds[1] >= wide.bottom() && chip.bounds[2] < strip.right());

    let prices = |out: egui::FullOutput| {
        let texts = painted_text(&out).into_iter();
        let prices = texts.filter(|text| text.parse::<f64>().is_ok());
        prices.collect::<std::collections::BTreeSet<_>>()
    };
    let mut at = |spot| {
        let events = vec![egui::Event::PointerMoved(spot)];
        prices(run_frame_with_events(&mut app, &ctx, events))
    };
    let [strip_shows, chart_shows] = [strip.center(), wide.center()].map(&mut at);
    let only = strip_shows.difference(&chart_shows).count();
    assert!(only >= 3, "{strip_shows:?} against {chart_shows:?}");

    app.active_tab_mut().paper.desk.armed = Some(crate::paper_trading::ArmedPlacement {
        side: quantick_engine::Side::Buy,
        kind: quantick_trading::EntryKind::Limit,
    });
    let edge = egui::pos2(wide.right() - 1.0, wide.bottom() - 40.0);
    drag_chart(&mut app, &ctx, edge, edge - egui::vec2(0.0, 20.0));
    assert!(app.active_tab().flow_pane.model.viewport.follows_live());
    drag_chart(&mut app, &ctx, edge, edge - egui::vec2(80.0, 0.0));
    let tab = app.active_tab();
    assert!(!tab.flow_pane.pv().is_auto(), "the drag scaled");
    assert!(!tab.flow_pane.model.viewport.follows_live(), "it panned");
    assert!(tab.paper.desk.armed.is_some() && tab.paper.working_orders().is_empty());
    click_chart(&mut app, &ctx, edge - egui::vec2(100.0, 0.0));
    let resting = app.active_tab().paper.working_orders().len();
    assert_eq!(resting, 1, "the same row clear of the edge takes the click");
    // Its line, back in view, is taken from the clear plot and never from the zone.
    app.active_tab_mut().flow_pane.pv_mut().reset();
    run_frame(&mut app, &ctx);
    let price = app.active_tab().paper.working_orders()[0].price;
    let price = price.expect("a limit").try_into().expect("finite");
    let row = price_y(&app, PaneSide::Flow, price);
    for (x, taken) in [(edge.x - 300.0, true), (edge.x, false)] {
        let at = egui::pos2(x, row);
        let press = vec![egui::Event::PointerMoved(at), pointer_button(at, true)];
        run_frame_with_events(&mut app, &ctx, press);
        let held = app.active_tab().paper.desk.gesture.active();
        assert_eq!(held, taken, "from {at:?}");
        run_frame_with_events(&mut app, &ctx, vec![pointer_button(at, false)]);
    }
    drag_chart(&mut app, &ctx, edge, edge - egui::vec2(0.0, 20.0));

    // Idle frames, so the double click is not read as a triple.
    for _ in 0..30 {
        run_frame(&mut app, &ctx);
    }
    click_chart(&mut app, &ctx, strip.center());
    click_chart(&mut app, &ctx, strip.center());
    let view = app.active_tab().flow_pane.pv();
    assert!(view.is_axis_open() && !view.is_auto(), "opened, not refit");
}

/// The part of the chart a closed axis is scaled from keeps the chart's own marks and
/// menu: the pointer reads there, but not with a ticket armed or the aim key held, and
/// a right click opens the chart's menu on the price under it, the axis's from the column.
#[test]
fn the_chart_beside_a_closed_axis_keeps_its_pointer_and_its_menu() {
    let (mut app, _cmd_rx) = app_with_history(50);
    let ctx = egui::Context::default();
    app.active_tab_mut().flow_pane.pv_mut().set_axis_open(false);
    for _ in 0..3 {
        run_frame(&mut app, &ctx);
    }
    let frame = &app.active_tab().flow_pane.frame;
    let plot = frame.chart_area.expect("drawn").egui();
    let at = plot.right_bottom() - egui::vec2(20.0, 60.0);
    let reads = |app: &mut QuantickApp, at, keys| {
        for _ in 0..2 {
            let onto = vec![egui::Event::PointerMoved(at)];
            run_frame_sized(app, &ctx, TEST_WINDOW, onto, keys);
        }
        app.active_tab().flow_pane.hover_pos.is_some()
    };
    assert!(reads(&mut app, at, egui::Modifiers::NONE));
    assert!(!reads(&mut app, at, egui::Modifiers::SHIFT), "the aim key");
    app.active_tab_mut().paper.desk.armed = Some(crate::paper_trading::ArmedPlacement {
        side: quantick_engine::Side::Buy,
        kind: quantick_trading::EntryKind::Limit,
    });
    assert!(!reads(&mut app, at, egui::Modifiers::NONE), "a ticket");
    app.active_tab_mut().paper.desk.armed = None;
    assert!(reads(&mut app, at, egui::Modifiers::NONE));

    let mut menu_at = |spot: egui::Pos2| {
        app.active_tab_mut().flow_pane.model.menu.price = None;
        for down in [true, false] {
            let events = vec![
                egui::Event::PointerMoved(spot),
                secondary_button(spot, down),
            ];
            run_frame_with_events(&mut app, &ctx, events);
        }
        let pane = &app.active_tab().flow_pane;
        let auto = pane.frame.auto_range.expect("fitted");
        let scale = pane.pv().scale(auto, plot.top(), plot.bottom());
        (pane.model.menu.price).map(|price| (scale.y(price) - spot.y).abs())
    };
    assert!(menu_at(at).is_some_and(|off| off < 0.5));
    assert_eq!(menu_at(egui::pos2(plot.right() + 5.0, at.y)), None);
}

/// The divider dragged to the wall says what a release would do, moves nothing
/// before it, and closes the axis on it; Esc and an up-and-down drag do not. The
/// strip pulled off the wall opens it. An armed ticket and a held aim key get no
/// order from any of it, a whole drag in one frame included.
#[test]
fn the_axis_divider_dragged_to_the_wall_closes_the_axis_and_places_no_order() {
    let (mut app, _cmd_rx) = app_with_history(50);
    let ctx = egui::Context::default();
    for _ in 0..3 {
        run_frame(&mut app, &ctx);
    }
    app.active_tab_mut().paper.desk.armed = Some(crate::paper_trading::ArmedPlacement {
        side: quantick_engine::Side::Buy,
        kind: quantick_trading::EntryKind::Limit,
    });
    let areas = |app: &QuantickApp| {
        let frame = &app.active_tab().flow_pane.frame;
        [frame.chart_area, frame.price_gutter].map(|at| at.expect("drawn").egui())
    };
    let is_open = |app: &QuantickApp| app.active_tab().flow_pane.pv().is_axis_open();
    let [plot, gutter] = areas(&app);
    let y = gutter.bottom() - 40.0;
    let grip = egui::pos2(gutter.left() + 1.0, y);
    let (wall, inside) = (
        egui::pos2(gutter.right() - 2.0, y),
        egui::pos2(plot.right() - 90.0, y),
    );
    let go = |app: &mut QuantickApp, events| {
        let out = run_frame_sized(app, &ctx, TEST_WINDOW, events, egui::Modifiers::SHIFT);
        let tab = app.active_tab();
        let orders = tab.paper.working_orders().len();
        assert!(orders == 0 && tab.paper.desk.armed.is_some(), "{orders}");
        painted_text(&out).concat()
    };
    let to = |at| vec![egui::Event::PointerMoved(at)];

    go(&mut app, press_at(grip, true));
    assert!(go(&mut app, to(wall)).contains("Release to close"));
    go(&mut app, vec![key_press(egui::Key::Escape)]);
    go(&mut app, press_at(wall, false));
    assert!(is_open(&app), "Esc called it off");

    let before = areas(&app);
    go(&mut app, press_at(grip, true));
    go(&mut app, to(wall));
    go(&mut app, Vec::new());
    assert_eq!((areas(&app), is_open(&app)), (before, true));
    go(&mut app, press_at(wall, false));
    assert!(!is_open(&app), "the release closed it");
    go(&mut app, Vec::new());

    go(&mut app, press_at(wall, true));
    assert!(go(&mut app, to(inside)).contains("Release to open"));
    go(&mut app, press_at(inside, false));
    assert!(is_open(&app), "pulled off the wall it opens");
    go(&mut app, Vec::new());

    assert!(app.active_tab().flow_pane.pv().is_auto());
    for events in [
        press_at(grip, true),
        to(grip - egui::vec2(0.0, 20.0)),
        press_at(wall, false),
    ] {
        go(&mut app, events);
    }
    let view = app.active_tab().flow_pane.pv();
    assert!(is_open(&app) && !view.is_auto(), "up and down it scales");
    // A frame so late that it holds the press and the move onto the plot.
    go(&mut app, [press_at(grip, true), to(inside)].concat());
    go(&mut app, press_at(inside, false));
    // One that holds the release too, off the divider and off the closed strip.
    for (from, open) in [(grip, true), (wall, false)] {
        let view = app.active_tab_mut().flow_pane.pv_mut();
        view.set_axis_open(open);
        go(&mut app, Vec::new());
        let whole = [press_at(from, true), press_at(inside, false)].concat();
        go(&mut app, whole);
        go(&mut app, Vec::new());
    }
    // The plot's last pixels are the closed axis's: a still click there is no order's either.
    let edge = wall - egui::vec2(9.0, 0.0);
    for down in [true, false] {
        go(&mut app, press_at(edge, down));
    }
}

/// A closed axis that ends at the split answers on every pixel of its strip: a
/// double click opens it, a drag off its arrow alone does, and the split stays. The
/// split still moves from its line and just past it, the time row's too. The two painters of
/// a split agree, and none of it gives an armed ticket an order.
#[test]
fn a_closed_axis_beside_a_split_opens_from_its_strip_and_the_split_still_moves() {
    for (preset, columns) in [("time+flow", true), ("charts-2", false)] {
        let (mut app, _cmd_rx) = app_with_history(50);
        let ctx = egui::Context::default();
        let layout = (crate::canvas_layout::LAYOUT_PRESETS.iter()).find(|at| at.id == preset);
        let layout = layout.expect("a registered preset");
        _ = quantick_session::tab::layout::pick(app.active_tab_mut(), layout);
        app.active_tab_mut().paper.desk.armed = Some(crate::paper_trading::ArmedPlacement {
            side: quantick_engine::Side::Buy,
            kind: quantick_trading::EntryKind::Limit,
        });
        for _ in 0..3 {
            run_frame(&mut app, &ctx);
        }
        assert_eq!(
            app.active_tab().canvas.column_painted(),
            columns,
            "{preset}"
        );
        let gutter = |app: &QuantickApp| {
            let gutter = app.active_tab().time_panes[0].frame.price_gutter;
            gutter.expect("the left chart drew").egui()
        };
        let is_open = |app: &QuantickApp| app.active_tab().time_panes[0].pv().is_axis_open();
        // Idle frames, so no press is read as the second of a double click.
        let close = |app: &mut QuantickApp| {
            let view = app.active_tab_mut().time_panes[0].pv_mut();
            view.set_axis_open(false);
            for _ in 0..30 {
                run_frame(app, &ctx);
            }
            gutter(app)
        };
        let strip = close(&mut app);
        let width = quantick_chart::price_tag::CLOSED_GUTTER_PX;
        assert!((strip.width() - width).abs() < 0.01, "{preset}: {strip:?}");
        let y = strip.center().y;
        for into in [0.5, 5.5, 9.5] {
            let from = egui::pos2(strip.left() + into, y);
            close(&mut app);
            drag_chart(&mut app, &ctx, from, from - egui::vec2(80.0, 0.0));
            assert_eq!(is_open(&app), into > 5.0, "{preset}: a drag from {into}");
            close(&mut app);
            click_chart(&mut app, &ctx, from);
            click_chart(&mut app, &ctx, from);
            assert!(is_open(&app), "{preset}: a double click at {into} opens it");
            assert_eq!(close(&mut app), strip, "{preset}: the split stood");
        }
        for (past, y) in [(0.5, y), (5.5, strip.bottom() + 5.0)] {
            let from = close(&mut app);
            let press = egui::pos2(from.right() + past, y);
            // The hand gets there before it presses.
            run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerMoved(press)]);
            drag_chart(&mut app, &ctx, press, press - egui::vec2(80.0, 0.0));
            let moved = from.right() - close(&mut app).right();
            assert!(
                (moved - 80.0).abs() < 1.0,
                "{preset}: {past} past it, {moved}"
            );
            assert!(
                !is_open(&app),
                "{preset}: the split's drag is not the axis's"
            );
        }
        // A still press in the grab is the split's too; clear of it the ticket places.
        for (open, past) in [(false, 3.0), (true, 3.0), (true, 30.0)] {
            let line = close(&mut app).right();
            let view = app.active_tab_mut().time_panes[0].pv_mut();
            view.set_axis_open(open);
            run_frame(&mut app, &ctx);
            let at = egui::pos2(line + past, strip.bottom() - 40.0);
            run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
            click_chart(&mut app, &ctx, at);
            let resting = app.active_tab().paper.working_orders().len();
            assert_eq!(resting, usize::from(past > 7.0), "{preset}: {open} {past}");
        }
    }
}

/// A press egui routed to a floating window is not a click on the pane
/// underneath it, and the press that focuses a pane is the press that acts.
///
/// The toast, the object manager and the inspector all float over the canvas:
/// their presses never move the focus, so the toast's Undo acts on the chart it
/// was offered for.
///
/// Delete removes the selection on the focused pane alone. Order entry is
/// proven through its consequence: a fully bracketed position's entry line
/// consumes a press without moving, so a vertical drag from it pans nothing on
/// *either* pane, because the press moves the focus to the pane it landed in.
#[test]
fn the_press_that_focuses_a_pane_is_the_one_that_acts_and_a_floating_window_is_not_a_pane() {
    let (mut h, _commands) = split_harness(200);
    let marks = |h: &AppHarness| {
        let tab = h.state().active_tab();
        [PaneSide::Flow, PaneSide::Time(0)].map(|side| tab.pane(side).drawings.items().len())
    };
    let place_on = |h: &mut AppHarness, side| {
        (h.state_mut().surfaces.toolrail).arm(Tool::Drawing(drawing_tool("horizontal-line")));
        let point = pane_point(h.state(), side);
        click_at(h, point);
    };
    // Delete follows focus: a mark on each pane, the time pane clicked last.
    for side in [PaneSide::Flow, PaneSide::Time(0)] {
        place_on(&mut h, side);
        set_scope_on(h.state_mut(), side, DrawingScope::ThisChart);
    }
    h.step();
    assert_eq!(marks(&h), [1, 1]);
    let focused = |h: &AppHarness| h.state().active_tab().focused_side();
    assert_eq!(focused(&h), PaneSide::Time(0), "clicked last");
    step_events(&mut h, vec![key_press(egui::Key::Delete)]);
    assert_eq!(marks(&h), [1, 0], "the focused pane's selection alone");

    // The Delete raised the toast's Undo over the flow pane, which has its own
    // selection. A fresh egui Area sizes itself on its first frame.
    h.step();
    h.step();
    let undo = (h.state().surfaces.toast.view.undo_rect()).expect("the toast offers Undo");
    let divider = (h.state().active_tab().ui.canvas_divider).expect("the split is on");
    assert!(
        undo.center().x > divider.right(),
        "the regression needs the toast's button to float over the *other* pane"
    );
    click_at(&mut h, undo.center());
    assert_eq!(focused(&h), PaneSide::Time(0), "no click behind it");
    assert_eq!(marks(&h), [1, 1], "Undo puts back the mark it offered");

    // The marks go, so the entry line is the only thing under the next presses.
    for side in [PaneSide::Flow, PaneSide::Time(0)] {
        (h.state_mut().active_tab_mut().pane_mut(side).drawings).delete_all();
    }

    h.state_mut().apply_toolbar_action(ToolbarAction::PaperBuy);
    let fill = trade(4);
    (h.state_mut().active_tab_mut()).ingest_live_trade_at(&fill, 0);
    h.step();
    // Both legs set, so the entry-line press starts no drag of a new leg.
    h.state_mut()
        .active_tab_mut()
        .paper
        .apply_sim_command_for_tests(quantick_trading::Command::SetBracket {
            stop_loss: Some(fill.price - rust_decimal::Decimal::from(10)),
            take_profit: Some(fill.price + rust_decimal::Decimal::from(10)),
        });
    let entry =
        rust_decimal::prelude::ToPrimitive::to_f64(&fill.price).expect("the fill price is finite");
    for side in [PaneSide::Time(0), PaneSide::Flow] {
        h.state_mut()
            .active_tab_mut()
            .pane_mut(side)
            .pv_mut()
            .reset();
        let chart = (h.state().active_tab().pane(side).frame.chart_area)
            .expect("the pane reported its rect")
            .egui();
        let start = egui::pos2(chart.center().x, price_y(h.state(), side, entry));
        assert!(chart.contains(start), "{side:?}: the line crosses it");
        drag_on(&mut h, start, start + egui::vec2(0.0, 40.0));
        let view = h.state().active_tab().pane(side).pv();
        assert!(view.is_auto(), "{side:?}: the entry line owns the gesture");
        assert_eq!(focused(&h), side, "the press that traded focused");
    }
}
