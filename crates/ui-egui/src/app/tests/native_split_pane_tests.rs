//! One flow pane: tick candles left of the divider, the WIN tape right of it,
//! one price axis the tape fits. Switched off, the original tick chart.
use super::*;
use quantick_chart::indicator_views::PaneSizing;
use quantick_layers::{LayerFacts, LayerState};

/// The WIN source declaration, as a feed switch applies it.
fn native_split(app: &mut QuantickApp) {
    assert!(
        app.active_tab_mut()
            .tape_mut()
            .apply_preset("mini index regions")
    );
    let config = app.active_tab().tape().cached_config();
    assert!(config.native_tape() && !config.tape_only());
}

fn facts(app: &QuantickApp) -> LayerFacts {
    let capabilities = app.active_tab().capabilities(&app.config);
    app.active_tab().flow_pane.layer_facts(Some(capabilities))
}

#[test]
fn the_native_tape_sits_beside_the_candles_behind_a_draggable_divider() {
    let (mut app, _commands) = app_with_history(200);
    native_split(&mut app);
    let mut h = app_harness(app, TEST_WINDOW);
    let app = h.state();
    let pane = &app.active_tab().flow_pane;
    let chart = pane.frame.chart_rect.expect("the canvas laid out").egui();
    let divider = pane
        .frame
        .lane_divider_x
        .expect("a divider between the candles and the tape");
    let lane = app.active_tab().tape().lane_width_px(chart.width());
    assert!((chart.right() - divider - lane).abs() < 1.0);
    assert!(
        divider - chart.left() >= chart.width() * 0.5,
        "the candles keep their side of the pane"
    );
    let facts = facts(app);
    assert!(facts.native_tape && !facts.tape_only);
    for layer in [
        ChartLayer::Footprint,
        ChartLayer::Drawings,
        ChartLayer::Bubbles,
        ChartLayer::CandleAggression,
    ] {
        assert!(
            LayerState::blocked(layer, facts).is_none_or(|block| !block.code.contains("tape")),
            "{layer:?} still paints left of the divider"
        );
    }

    // The divider is laid out by the first frame's draw, after that frame's
    // gestures ran, so its handle is first registered by the second frame. A
    // press is hit-tested against the handles of the frame before it: the
    // harness's two frames leave the handle on screen, as a trader always has.
    let y = chart.center().y;
    drag_on(
        &mut h,
        egui::pos2(divider, y),
        egui::pos2(divider - 100.0, y),
    );
    h.step();
    let app = h.state();
    let wider = app.active_tab().tape().lane_width_px(chart.width());
    assert!(
        (wider - (lane + 100.0)).abs() < 2.0,
        "dragging the divider left gives the tape more room: {lane} -> {wider}"
    );
    assert!(app.active_tab().tape().cached_config().native_tape());
}

/// A whole number of pixels, so two windows lay the tape out alike.
const OPEN: PaneSizing = PaneSizing::Manual(128.0);

/// The flow pane of a `height` px window, its tape `alone` or beside the
/// candles, with a CVD pane of each of `cvds` and, beside any, an EMA. A pane
/// to `trade` on has a live print at 100.05, the paper venue's mark and tick.
fn tape_pane(height: f32, alone: bool, cvds: &[PaneSizing], trade: bool) -> AppHarness {
    let (mut app, _commands) = app_with_history(200);
    native_split(&mut app);
    switch_layer(&mut app, ChartLayer::TapeOnly, alone);
    let tab = app.active_tab_mut();
    if trade {
        let mut live = super::trade(201);
        live.price = Decimal::new(10005, 2);
        tab.ingest_live_trade_at(&live, live.timestamp_ms);
    }
    let ema = (!cvds.is_empty()).then_some("native.ema");
    for id in cvds.iter().map(|_| "native.cvd").chain(ema) {
        let source = quantick_chart::indicator_session::IndicatorSource::Native {
            id: id.to_owned(),
            values: Vec::new(),
        };
        tab.flow_pane.add_indicator(source);
    }
    let mut h = app_harness(app, egui::vec2(TEST_WINDOW.x, height));
    for _ in 0..3 {
        let tab = h.state_mut().active_tab_mut();
        tab.flow_pane.indicator_worker.flush();
        tab.tape_mut().flush_for_test();
        for (pane, sizing) in (tab.flow_pane.indicators.visible_panes_mut()).zip(cvds) {
            pane.sizing = *sizing;
        }
        h.step();
    }
    // The view holds the fit of whichever height the first prints met: fit the
    // settled one afresh.
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    assert_eq!(pane.indicators.visible_panes().count(), cvds.len());
    pane.pv_mut().reset();
    pane.frame.auto_range = None;
    h.step();
    h
}

fn chart_of(h: &AppHarness) -> egui::Rect {
    let chart = h.state().active_tab().flow_pane.frame.chart_rect;
    chart.expect("laid out").egui()
}

/// The flow pane's working orders: side, price in cents and size.
fn orders_of(h: &AppHarness) -> Vec<(quantick_engine::Side, i64, Decimal)> {
    let orders = h.state().active_tab().paper.working_orders().iter();
    let order = |order: &quantick_trading::Order| {
        let cents = order.price.unwrap() * Decimal::from(100);
        (order.side, i64::try_from(cents).unwrap(), order.quantity)
    };
    orders.map(order).collect()
}

/// A click over the tape rests one contract at the price of its height,
/// whatever stands under the candles: a buy with Shift, a sell with Alt. The
/// lowest is 6 px off the tape's bottom edge.
#[test]
fn an_order_click_over_the_tape_rests_at_the_price_of_its_height() {
    use quantick_engine::Side::{Buy, Sell};
    let (shut, tall, short) = (PaneSizing::Collapsed, TEST_WINDOW.y, 360.0);
    let whole = [10175, 10137, 10086, 10034, 9992];
    let low = [10194, 10149, 10087, 10025, 9975];
    let rows: [(f32, bool, &[PaneSizing], [i64; 5]); 9] = [
        (tall, false, &[], whole),
        (tall, false, &[OPEN], whole),
        (tall, false, &[shut], whole),
        (tall, false, &[OPEN, shut, OPEN], whole),
        (short, false, &[OPEN], low),
        (tall, true, &[], whole),
        (tall, true, &[OPEN], whole),
        (tall, true, &[OPEN, shut, OPEN], whole),
        (short, true, &[OPEN], low),
    ];
    let clicked = rows.map(|(height, alone, cvds, _)| {
        let mut h = tape_pane(height, alone, cvds, true);
        let chart = chart_of(&h);
        let (buy, sell) = ((egui::Modifiers::SHIFT, Buy), (egui::Modifiers::ALT, Sell));
        let clicks = [
            (0.12, buy),
            (0.3, sell),
            (0.55, buy),
            (0.8, sell),
            (1.0, buy),
        ];
        clicks.map(|(down, (keys, side))| {
            let foot = h.state().active_tab().flow_pane.frame.sides.tape_bottom;
            let y = chart.top() + (foot.max(chart.bottom()) - chart.top() - 6.0) * down;
            click_with(&mut h, egui::pos2(chart.right() - 80.0, y), keys);
            let order = *orders_of(&h).last().expect("the click rested");
            assert_eq!((order.0, order.2), (side, Decimal::ONE), "{cvds:?} {down}");
            order.1
        })
    });
    assert_eq!(clicked, rows.map(|row| row.3));
}

/// A click whose press falls on the frame that takes the candles away, or
/// brings them back, aims at a scale the trader has not seen: it rests nothing.
/// The next one rests at the price its aim shows.
#[test]
fn an_order_click_as_the_candles_come_or_go_rests_nothing() {
    use quantick_engine::Side::Buy;
    for (alone, cents, shown) in [(false, 10114, "101.14"), (true, 10095, "100.95")] {
        for one_frame in [true, false] {
            let mut h = tape_pane(TEST_WINDOW.y, alone, &[OPEN], true);
            let at = chart_of(&h).center() + egui::vec2(300.0, 0.0);
            switch_layer(h.state_mut(), ChartLayer::TapeOnly, !alone);
            let mut frames = vec![press_at(at, true), press_at(at, false)];
            if one_frame {
                frames = vec![frames.concat()];
            }
            step_with_modifiers(&mut h, frames, egui::Modifiers::SHIFT);
            assert_eq!(orders_of(&h), [], "alone {alone}, {one_frame}");
            let aim = painted_text(&move_with(&mut h, at, egui::Modifiers::SHIFT));
            assert!(aim.iter().any(|text| text == shown), "{aim:?}");
            click_with(&mut h, at, egui::Modifiers::SHIFT);
            assert_eq!(orders_of(&h), [(Buy, cents, Decimal::ONE)]);
        }
    }
    // Pressed before the switch, Shift down to the end: it drops the press,
    // however late the release. Without the switch the same press rests one.
    for (alone, wait) in [(false, 0), (false, 2), (true, 0), (true, 2)] {
        for (switched, rested) in [(true, 0), (false, 1)] {
            let mut h = tape_pane(TEST_WINDOW.y, alone, &[OPEN], true);
            let at = chart_of(&h).center() + egui::vec2(300.0, 0.0);
            let shift = egui::Modifiers::SHIFT;
            // Not `step_with_modifiers`: its queued key release would drop the press.
            step_with(&mut h, [held(shift, press_at(at, true))]);
            let press = h.state().active_tab().paper.desk.gesture.entry_press;
            assert!(press.is_some(), "the press aimed an order");
            if switched {
                switch_layer(h.state_mut(), ChartLayer::TapeOnly, !alone);
            }
            let mut frames = vec![vec![]; wait];
            frames.push(press_at(at, false));
            step_with_modifiers(&mut h, frames, shift);
            let orders = orders_of(&h);
            assert_eq!(
                orders.len(),
                rested,
                "alone {alone}, wait {wait}: {orders:?}"
            );
        }
    }
}

/// Every shape seen inside `area`, with the part its clip shows.
fn shapes_in(h: &AppHarness, area: egui::Rect) -> Vec<(egui::Rect, String)> {
    let shapes = h.output().shapes.iter().map(|clipped| {
        let seen = (clipped.shape.visual_bounding_rect()).intersect(clipped.clip_rect);
        let drawn = match &clipped.shape {
            egui::Shape::Text(text) => format!("{:?}", text.galley.job),
            shape => format!("{shape:?}"),
        };
        (seen, drawn)
    });
    let inside = |(seen, _): &(egui::Rect, String)| seen.intersect(area).is_positive();
    shapes.filter(inside).collect()
}

/// Indicators belong to the candles: the tape paints the same shapes with and
/// without them, down to the time strip.
#[test]
fn the_tape_paints_the_same_with_and_without_indicators() {
    let [with, without] = [2, 0].map(|cvds| {
        let mut h = tape_pane(TEST_WINDOW.y, false, &[OPEN; 2][..cvds], false);
        // A CVD's numbers widen an open axis; closed, it is as wide without one.
        let pane = &mut h.state_mut().active_tab_mut().flow_pane;
        pane.pv_mut().set_axis_open(false);
        h.run_steps(2);
        let pane = &mut h.state_mut().active_tab_mut().flow_pane;
        pane.pv_mut().reset();
        pane.frame.auto_range = None;
        h.run_steps(2);
        let (frame, chart) = (&h.state().active_tab().flow_pane.frame, chart_of(&h));
        let left = frame.lane_divider_x.unwrap() + 2.0;
        let foot = frame.time_strip.unwrap().egui().top();
        let side = egui::Rect::from_x_y_ranges(left..=chart.right() - 2.0, chart.top()..=foot);
        let mut shapes = shapes_in(&h, side);
        // The canvas behind the pane, down to the time strip's bottom.
        shapes.retain(|(seen, _)| *seen != frame.plot_area.unwrap().egui());
        shapes
    });
    assert!(!with.is_empty(), "the tape painted");
    assert_eq!(with, without);
}

/// The tape alone gives a CVD pane no room: the same picture as without it,
/// down to the price a buy aims at 6 px off the bottom edge.
#[test]
fn the_tape_alone_takes_the_whole_height() {
    let [with, without] = [1, 0].map(|cvds| {
        let mut h = tape_pane(TEST_WINDOW.y, true, &[OPEN][..cvds], true);
        let chart = chart_of(&h);
        let at = chart.right_bottom() - egui::vec2(80.0, 6.0);
        move_with(&mut h, at, egui::Modifiers::SHIFT);
        // Right of the names an indicator keeps in the pane's corner, to the gutter.
        let plot = h.state().active_tab().flow_pane.frame.plot_area;
        shapes_in(&h, plot.unwrap().egui().with_min_x(chart.center().x))
    });
    assert!(with.iter().any(|(_, shape)| shape.contains("99.92")));
    assert_eq!(with, without);
}

/// A sub-pane's resize edge, name row and collapsed strip answer under the
/// candles only: under the live strip and the tape the pointer finds none.
/// The edge's band over the chart is dead to orders all along it.
#[test]
fn a_sub_pane_takes_the_pointer_under_the_candles_only() {
    use egui::CursorIcon::{self, PointingHand, ResizeVertical};
    let (edge, name, strip) = (
        (OPEN, -4.0, ResizeVertical),
        (OPEN, 9.0, PointingHand),
        (PaneSizing::Collapsed, 10.0, PointingHand),
    );
    let mut h = tape_pane(TEST_WINDOW.y, false, &[OPEN], true);
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    pane.set_layer_visible(ChartLayer::LiveStrip, true, &mut Default::default());
    let mut spots = [egui::Pos2::ZERO; 3];
    for (sizing, down, icon) in [name, strip, edge] {
        let pane = &mut h.state_mut().active_tab_mut().flow_pane;
        pane.indicators.visible_panes_mut().next().unwrap().sizing = sizing;
        h.run_steps(2);
        let (chart, frame) = (chart_of(&h), &h.state().active_tab().flow_pane.frame);
        let live_strip = (frame.candles_right.unwrap() + frame.lane_divider_x.unwrap()) / 2.0;
        spots = [chart.left() + 100.0, live_strip, chart.right() - 80.0]
            .map(|x| egui::pos2(x, chart.bottom() + down));
        let icons = spots.map(|at| {
            let moved = move_with(&mut h, at, egui::Modifiers::NONE);
            moved.platform_output.cursor_icon
        });
        let past = CursorIcon::Default;
        assert_eq!(icons, [icon, past, past], "{sizing:?}, {down} px down");
    }
    // An aim with Shift held, and a menu on a right click.
    let answers = |h: &mut AppHarness, at| {
        move_with(h, at, egui::Modifiers::SHIFT);
        let aim = h.state().active_tab().paper.aiming();
        let right = [true, false].map(|down| vec![secondary_button(at, down)]);
        step_with(h, right.into_iter().chain([vec![]]));
        let menu = egui::Popup::is_any_open(&h.ctx);
        egui::Popup::close_all(&h.ctx);
        h.step();
        [aim, menu]
    };
    // The band ends 4 px above the edge: at 5 px the tape is alive, and its
    // order stands near enough to be grabbed from inside the band.
    let above = spots[2] - egui::vec2(0.0, 1.0);
    assert_eq!(answers(&mut h, above), [true; 2]);
    click_with(&mut h, above, egui::Modifiers::SHIFT);
    let rested = orders_of(&h);
    assert_eq!(rested.len(), 1);
    let bottom = chart_of(&h).bottom();
    // Under the live strip nothing answers; the tape goes on beside the panes.
    for at in spots[..2].iter().copied().rev() {
        assert_eq!(answers(&mut h, at), [false; 2], "{at}: an aim or a menu");
        click_with(&mut h, at, egui::Modifiers::SHIFT);
        assert_eq!(chart_of(&h).bottom(), bottom, "{at}: resized");
        drag_on(&mut h, at, at - egui::vec2(0.0, 40.0));
        h.step();
        assert_eq!(orders_of(&h), rested, "{at}: an order");
    }
    assert_eq!(
        chart_of(&h).bottom(),
        bottom - 40.0,
        "the candles' edge resizes"
    );
}

/// A press that crosses the dead band's border, either way, within a frame or
/// over two, rests nothing. A pixel further up, the same press rests one.
#[test]
fn a_press_that_crosses_the_dead_bands_border_rests_nothing() {
    let mut rested = vec![];
    for (from, to) in [(4.0, 5.0), (5.0, 4.0), (5.0, 6.0)] {
        for split in 0..3 {
            let mut h = tape_pane(TEST_WINDOW.y, false, &[OPEN], true);
            let edge = chart_of(&h).left_bottom() + egui::vec2(200.0, 0.0);
            let [from, to] = [from, to].map(|up| edge - egui::vec2(0.0, up));
            move_with(&mut h, from, egui::Modifiers::SHIFT);
            // All in one frame, the release in a second, or the move there too.
            let mut events = press_at(from, true);
            events.push(egui::Event::PointerMoved(to));
            events.push(pointer_button(to, false));
            let late = events.split_off([4, 3, 2][split]);
            step_with_modifiers(&mut h, [events, late], egui::Modifiers::SHIFT);
            rested.push(orders_of(&h).len());
        }
    }
    assert_eq!(rested, [0, 0, 0, 0, 0, 0, 1, 1, 1]);
}

/// A drag over the candles pans them through history and, up and down, the
/// shared price axis (trader 2026-09-29: up and down back, as before); it
/// never moves the tape's time. The tape off, the original chart.
#[test]
fn dragging_the_candles_pans_them_and_the_shared_axis_but_never_the_tapes_time() {
    let (mut app, _commands) = app_with_history(200);
    native_split(&mut app);
    let mut h = app_harness(app, TEST_WINDOW);
    let app = h.state();
    let (chart, divider, total) = {
        let pane = &app.active_tab().flow_pane;
        let total =
            pane.series.state.bars().len() + usize::from(pane.series.state.partial().is_some());
        (
            pane.frame.chart_rect.unwrap().egui(),
            pane.frame.lane_divider_x.unwrap(),
            total,
        )
    };
    let window = app.active_tab().tape().live_lane_window();
    let start = egui::pos2((chart.left() + divider) / 2.0, chart.center().y);
    let end = start + egui::vec2(180.0, 90.0);
    let edge = app
        .active_tab()
        .flow_pane
        .model
        .viewport
        .right_edge_bar(total);
    drag_on(&mut h, start, end);
    h.step();
    let app = h.state();
    let pane = &app.active_tab().flow_pane;
    assert!(
        pane.model.viewport.right_edge_bar(total) < edge,
        "the candles moved back through history"
    );
    assert!(!pane.pv().is_auto(), "the shared axis panned: manual Y");
    let tape = app.active_tab().tape();
    assert!(tape.tape_end().is_live(), "the tape's time did not move");
    assert_eq!(tape.live_lane_window(), window);

    // Tape off: the original tick chart, candle fit and original gestures.
    switch_layer(h.state_mut(), ChartLayer::TapeChart, false);
    h.step();
    let app = h.state();
    let off = &app.active_tab().flow_pane.frame;
    let rail = off.candles_right.map(|x| chart.right() - x);
    assert_eq!(off.lane_divider_x, None, "no lane");
    assert_eq!(rail, None);
    assert!(!facts(app).native_tape);
    drag_on(&mut h, start, end);
    h.step();
    assert!(
        !h.state().active_tab().flow_pane.pv().is_auto(),
        "without the tape a vertical drag pans prices, as it always did"
    );
}

/// With the tape off the time labels and the candles share the right edge left of
/// the rail, so every label stands exactly under its bar.
#[test]
fn candles_only_time_labels_stand_under_their_bars() {
    let (mut app, _commands) = app_with_history(50);
    switch_layer(&mut app, ChartLayer::TapeChart, false);
    let mut h = pinned_harness(app, TEST_WINDOW);
    let px_per_bar = 11.0;
    let flow = &mut h.state_mut().active_tab_mut().flow_pane;
    flow.model.viewport.set_px_per_bar(px_per_bar);
    h.step();
    let output = h.output();
    let pane = &h.state().active_tab().flow_pane;
    let frame = &pane.frame;
    let strip = frame
        .time_strip
        .expect("the draw published the strip")
        .egui();
    let candles_right = frame.candles_right.unwrap_or(strip.right());
    let (viewport, total) = (pane.shown_viewport(), pane.slots());
    let bars: Vec<f32> = (0..total)
        .map(|index| viewport.x_center(index, candles_right, total))
        .collect();
    let labels: Vec<f32> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if strip.contains(text.visual_bounding_rect().center()) => {
                Some(text.visual_bounding_rect().center().x)
            }
            _ => None,
        })
        .collect();
    assert!(!labels.is_empty(), "the strip writes its clock");
    // The bars' own stretch: the strip's captions stand off to the left of it.
    let first_bar = bars[0] - px_per_bar;
    let labels: Vec<f32> = labels.into_iter().filter(|x| *x >= first_bar).collect();
    assert!(!labels.is_empty(), "a label stands under the bars");
    for x in labels {
        let nearest = bars
            .iter()
            .map(|bar| (bar - x).abs())
            .fold(f32::MAX, f32::min);
        assert!(nearest <= 1.0, "label at {x} is {nearest} px off its bar");
    }
}

/// Each mode starts at its own fit. A manual Y set beside the candles
/// belongs to the split; entering tape only from it starts the full tape at
/// its own fit, as entering it from the ordinary lane always did.
#[test]
fn entering_tape_only_from_the_split_starts_at_the_tapes_own_fit() {
    let (mut app, _commands) = app_with_history(200);
    native_split(&mut app);
    let mut h = app_harness(app, TEST_WINDOW);
    let auto = (h.state().active_tab())
        .flow_pane
        .frame
        .auto_range
        .expect("the split fits its axis");
    h.state_mut()
        .active_tab_mut()
        .flow_pane
        .pv_mut()
        .pan(25.0, auto);
    h.step();
    assert!(
        !h.state().active_tab().flow_pane.pv().is_auto(),
        "the split keeps the trader's own Y"
    );
    switch_layer(h.state_mut(), ChartLayer::TapeOnly, true);
    h.step();
    assert!(
        h.state().active_tab().flow_pane.pv().is_auto(),
        "tape only opens at the tape's own fit"
    );
}

/// Gutter travel per frame in [`flip_travel`]: a steady hand, not a flick.
const DRAG_STEP_PX: f32 = 5.0;

/// The gutter travel main needs to flip from auto-fit:
/// `AXIS_ZOOM_DRAG_PX · ln(FLIP_SPAN_FACTOR · FLIP_REARM_FRACTION)`, about
/// 546px, where the bars are flat enough to turn over.
fn main_flip_travel_px() -> f32 {
    use quantick_chart::price_view::{FLIP_REARM_FRACTION, FLIP_SPAN_FACTOR};
    (150.0 * (FLIP_SPAN_FACTOR * FLIP_REARM_FRACTION).ln()) as f32
}

/// One continuous downward drag on the price gutter from auto-fit, the
/// market going quiet a third of the way in — a burst at one price, two
/// minutes on, so the prints the tape held age out of its window. Returns
/// the travel at which the chart turned over, `None` if 2000px never did.
fn flip_travel(mut app: QuantickApp) -> Option<f32> {
    for agg_id in 201..=400 {
        app.active_tab_mut()
            .ingest_live_trade_at(&trade(agg_id), 10_000 + agg_id as i64);
    }
    let mut h = app_harness(app, TEST_WINDOW);
    h.state_mut().active_tab_mut().tape_mut().flush_for_test();
    h.run_steps(2);
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    assert!(pane.pv().is_auto());
    // The flow pane opens with "Flip on drag" off; the flip is what this measures.
    pane.pv_mut().set_flip_on_drag(true);
    let gutter = pane.frame.price_gutter;
    let start = gutter
        .expect("the draw published the gutter")
        .egui()
        .center();
    let press = press_at(start, true);
    step_with(&mut h, [press]);
    let mut travel = 0.0;
    while travel < 2000.0 {
        travel += DRAG_STEP_PX;
        if travel == 180.0 {
            for agg_id in 401..=440 {
                let mut print = trade(agg_id);
                print.timestamp_ms += 120_000;
                print.price = Decimal::from(101);
                let tab = h.state_mut().active_tab_mut();
                tab.ingest_live_trade_at(&print, 130_000 + agg_id as i64);
            }
            h.state_mut().active_tab_mut().tape_mut().flush_for_test();
        }
        let at = start + egui::vec2(0.0, travel);
        step_with(&mut h, [vec![egui::Event::PointerMoved(at)]]);
        if h.state().active_tab().flow_pane.pv().is_inverted() {
            return Some(travel);
        }
    }
    None
}

/// The flip is a strong squeeze beside the tape exactly as without it
/// (trader 2026-09-30: dragging the axis turned the chart over far too
/// soon). The tape fits the shared axis to a few recent prints; when they
/// narrow, that fit shrinks under the drag, and a threshold measured against
/// it arrived early: 450px here, almost at once on an index tape whose one
/// quiet price fits a single point. With the tape on and off, the drag from
/// auto-fit flips only after main's travel.
#[test]
fn an_expanding_gutter_drag_flips_only_after_mains_travel_with_the_tape_on_or_off() {
    let main = main_flip_travel_px();

    let (app, _commands) = app_with_history(200);
    let off = flip_travel(app).expect("the tape off, the drag flips");
    assert!(
        off >= main && off <= main + 3.0 * DRAG_STEP_PX,
        "the tape off flips at main's travel: {off}px, main {main}px"
    );

    let (mut app, _commands) = app_with_history(200);
    native_split(&mut app);
    let on = flip_travel(app).expect("beside the tape, the drag still flips");
    assert!(
        on >= main,
        "beside the tape the flip waits for main's travel: {on}px, main {main}px"
    );
}

#[test]
fn control_pointer_hit_uses_tapes_full_height_scale_when_cvd_is_open() {
    let mut h = tape_pane(640.0, false, &[OPEN], false);
    let chart = chart_of(&h);
    let flow_chart = crate::scene_painter::flow_rect(chart);
    let pane = &h.state().active_tab().flow_pane;
    let tape = pane
        .frame
        .sides
        .rect(flow_chart, quantick_orderflow::LaneSide::Tape)
        .egui();
    assert!(
        tape.bottom() > chart.bottom() + 40.0,
        "tape reaches below the trail when CVD is open"
    );
    let auto = pane.frame.auto_range.expect("auto range");
    let tape_scale = pane.pv().scale(auto, tape.top(), tape.bottom());
    let trail_scale = pane.pv().scale(auto, chart.top(), chart.bottom());
    let x = tape.center().x;

    for (label, y) in [
        ("upper_tape", chart.center().y),
        ("lower_tape", (chart.bottom() + tape.bottom()) * 0.5),
    ] {
        step_with(&mut h, [vec![egui::Event::PointerMoved(egui::pos2(x, y))]]);
        let tab = h.state().active_tab();
        let hit = tab
            .flow_pane
            .hit_test()
            .control_pointer_hit()
            .unwrap_or_else(|| panic!("{label}: cursor hit on tape"));
        let price = hit.axis_value.expect("axis_value on tape");
        let expected = tape_scale.price_at(y);
        let trail_wrong = trail_scale.price_at(y);
        assert!(
            (price - expected).abs() < 1e-6,
            "{label}: expected tape price {expected}, got {price} (trail would be {trail_wrong})"
        );
        assert!(
            (price - trail_wrong).abs() > 1e-4,
            "{label}: tape and trail scales must differ at y={y}"
        );
    }
}
