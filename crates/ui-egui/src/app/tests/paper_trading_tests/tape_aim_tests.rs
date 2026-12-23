//! Shift/Alt order entry over the tape. The flow pane's tape lane shares the
//! pane's price axis, so the aim and its press work there exactly as they do
//! over candles, in every tape mode. The pane header keeps its own press.
use super::*;
use quantick_paper::desk::geometry::{CLICK_TRAVEL_PX, CREATE_DECIDE_THRESHOLD_PX};

/// The tape modes a flow pane offers, and how a test enters each.
#[derive(Debug, Clone, Copy)]
enum TapeMode {
    /// The tape lane beside the candles, the shipped default.
    Chart,
    /// The tape alone across the whole plot.
    Only,
    /// The WIN source's native tape beside its tick candles.
    Native,
}

/// A flow pane with 200 backfilled prints in `mode`, then one live print at
/// 100.05: it marks the paper venue and teaches it a cent tick, so a level
/// a quarter down the plot is a real price above the mark. Laid out by the
/// harness's two setup frames, so the divider is published.
fn tape_app(mode: TapeMode) -> AppHarness {
    let (mut app, _commands) = app_with_history(200);
    match mode {
        TapeMode::Chart => switch_layer(&mut app, ChartLayer::TapeChart, true),
        TapeMode::Only => switch_layer(&mut app, ChartLayer::TapeOnly, true),
        TapeMode::Native => assert!(
            app.active_tab_mut()
                .tape_mut()
                .apply_preset("mini index regions")
        ),
    }
    let live = quantick_engine::Trade {
        price: Decimal::new(10005, 2),
        ..trade(201)
    };
    app.active_tab_mut()
        .ingest_live_trade_at(&live, live.timestamp_ms);
    let h = app_harness(app, TEST_WINDOW);
    let mark = h.state().active_tab().paper.mark_price();
    assert_eq!(
        mark,
        Some(Decimal::new(10005, 2)),
        "{mode:?}: the live mark"
    );
    h
}

/// The flow pane's plot, tape lane included.
fn plot(app: &QuantickApp) -> egui::Rect {
    let area = app.active_tab().flow_pane.frame.chart_area;
    area.expect("the pane laid out").egui()
}

/// A quarter down the plot, at `x`: above the mark in every mode's fit.
fn at_x(app: &QuantickApp, x: f32) -> egui::Pos2 {
    let chart = plot(app);
    egui::pos2(x, chart.top() + chart.height() * 0.25)
}

/// The middle of the tape lane, a quarter down the plot.
fn on_the_tape(app: &QuantickApp) -> egui::Pos2 {
    at_x(app, (divider_x(app) + plot(app).right()) / 2.0)
}

/// The price a press at `at` should rest at: the pane's own axis, snapped
/// to the venue's tick.
fn pointer_price(app: &QuantickApp, at: egui::Pos2) -> Decimal {
    let raw = price_at_y(app, PaneSide::Flow, at.y);
    app.active_tab().paper.account().snap(raw)
}

/// The row an order at `price` paints on.
fn row_of(app: &QuantickApp, price: Decimal) -> f32 {
    let price = rust_decimal::prelude::ToPrimitive::to_f64(&price).expect("a price");
    price_y(app, PaneSide::Flow, price)
}

/// The one working order, as (side, price).
fn the_order(app: &QuantickApp) -> (quantick_engine::Side, Decimal) {
    let orders = app.active_tab().paper.working_orders();
    assert_eq!(orders.len(), 1, "one press, one order: {orders:?}");
    (orders[0].side, orders[0].price.expect("a resting order"))
}

/// Tape only lays the lane over the whole plot: the divider sits on the
/// plot's left edge, and the aim still lives anywhere across it.
#[test]
fn tape_only_aims_across_the_whole_plot() {
    let mut h = tape_app(TapeMode::Only);
    let chart = plot(h.state());
    assert!(
        (divider_x(h.state()) - chart.left()).abs() < 1.0,
        "no candles beside it"
    );
    let at = at_x(h.state(), chart.left() + chart.width() * 0.1);
    let price = pointer_price(h.state(), at);
    click_with(&mut h, at, egui::Modifiers::SHIFT);
    assert_eq!(the_order(h.state()), (quantick_engine::Side::Buy, price));
}

/// The buy key, the sell key, and a sell limit armed from the ticket.
const HANDS: [(egui::Modifiers, quantick_engine::Side); 3] = [
    (egui::Modifiers::SHIFT, quantick_engine::Side::Buy),
    (egui::Modifiers::ALT, quantick_engine::Side::Sell),
    (egui::Modifiers::NONE, quantick_engine::Side::Sell),
];

fn hand_app(mode: TapeMode, keys: egui::Modifiers) -> AppHarness {
    let mut h = tape_app(mode);
    if keys.is_none() {
        arm_a_sell(h.state_mut());
    }
    h
}

/// A drag pans and sends nothing; the click after it rests the only order.
#[test]
fn a_drag_pans_and_the_click_after_it_rests_the_only_order() {
    for mode in [TapeMode::Chart, TapeMode::Only, TapeMode::Native] {
        for ((keys, side), travel) in HANDS.into_iter().flat_map(|k| [(k, 60.0), (k, -60.0)]) {
            let mut h = hand_app(mode, keys);
            let start = on_the_tape(h.state());
            let [end, at] = [1.0, 1.5].map(|far| start + egui::vec2(0.0, travel * far));
            let before = pointer_price(h.state(), end);
            drag_with(&mut h, start, end, keys);
            assert_ne!(pointer_price(h.state(), end), before, "{mode:?}: it pans");
            let orders = h.state().active_tab().paper.working_orders();
            assert_eq!(orders, [], "{mode:?} {side:?} {travel}: the drag");
            move_with(&mut h, at, keys);
            let price = pointer_price(h.state(), at);
            click_with(&mut h, at, keys);
            assert_eq!(the_order(h.state()), (side, price), "{mode:?} {travel}");
        }
    }
}

/// Where the button went down and up, not where its frame left the pointer.
#[test]
fn a_click_is_read_where_the_button_moved() {
    let max = egui::InputOptions::default().max_click_dist;
    assert_eq!(CLICK_TRAVEL_PX, max);
    for (keys, _) in HANDS {
        let at = on_the_tape(hand_app(TapeMode::Chart, keys).state());
        let [near, far] = [1.0, 60.0].map(|down| at + egui::vec2(0.0, down));
        let moved = |to| vec![egui::Event::PointerMoved(to)];
        let [down, up, up_far] =
            [(at, true), (at, false), (far, false)].map(|(p, d)| press_at(p, d));
        let drag = vec![[down.clone(), up_far].concat()];
        let click = vec![[down.clone(), up.clone(), moved(far)].concat()];
        let late = vec![down.clone(), [up, moved(far)].concat()];
        let mut slow = vec![vec![]; 60];
        slow[0] = down;
        slow.extend([moved(near), vec![], press_at(near, false)]);
        for (what, frames, sent) in [
            ("a drag in one frame", drag, None),
            ("a click in one frame", click, Some(at)),
            ("the hand gone in the release's frame", late, Some(at)),
            ("held for a second, trembling", slow, Some(near)),
        ] {
            let mut h = hand_app(TapeMode::Chart, keys);
            let price = sent.map(|at| Some(pointer_price(h.state(), at)));
            step_with_modifiers(&mut h, frames, keys);
            let orders = h.state().active_tab().paper.working_orders();
            let prices = orders.iter().map(|order| order.price);
            assert!(prices.eq(price), "{keys:?}: {what}: {orders:?}");
        }
    }
}

/// Both are back for the release, which still sends nothing.
#[test]
fn a_press_that_lost_the_focus_or_the_screen_sends_nothing() {
    use quantick_control_handlers::home_tab::{leave_home, show_home};
    for ((keys, _), home) in HANDS.into_iter().flat_map(|k| [(k, false), (k, true)]) {
        let mut h = hand_app(TapeMode::Chart, keys);
        let at = on_the_tape(h.state());
        step_with_modifiers(&mut h, [press_at(at, true)], keys);
        if home {
            show_home(h.state_mut().as_window()).unwrap();
        }
        h.input_mut().focused = home;
        step_with_modifiers(&mut h, [vec![], vec![]], keys);
        leave_home(h.state_mut().as_window()).unwrap();
        h.input_mut().focused = true;
        step_with_modifiers(&mut h, [press_at(at, false)], keys);
        let orders = h.state().active_tab().paper.working_orders();
        assert_eq!(orders, [], "{keys:?}, home: {home}");
    }
}

/// The header's side switch is chrome, not a price: with the buy key down or a
/// ticket armed, a press on it moves the view, raises no aim and rests nothing.
#[test]
fn the_view_button_keeps_its_press_with_shift_down_and_under_an_armed_ticket() {
    use quantick_chart::pane_header::HeaderControl;
    use quantick_orderflow::LaneView;
    let view_button = |app: &QuantickApp| {
        let controls = &app.active_tab().flow_pane.frame.header_controls;
        controls
            .iter()
            .find_map(|(control, rect)| {
                (*control == HeaderControl::Side(quantick_orderflow::LaneSide::Tape))
                    .then_some(rect.center())
            })
            .expect("the header painted its side switch")
    };
    let view = |app: &QuantickApp| app.active_tab().tape().cached_config().live_lane.view();

    let mut h = tape_app(TapeMode::Chart);
    let at = view_button(h.state());
    move_with(&mut h, at, egui::Modifiers::SHIFT);
    assert!(
        !h.state().active_tab().paper.aiming(),
        "Shift on it aims nowhere"
    );
    click_with(&mut h, at, egui::Modifiers::SHIFT);
    assert!(h.state().active_tab().paper.working_orders().is_empty());
    assert_eq!(view(h.state()), LaneView::CandlesOnly);

    let mut h = tape_app(TapeMode::Chart);
    arm_a_sell(h.state_mut());
    let at = view_button(h.state());
    click_with(&mut h, at, egui::Modifiers::NONE);
    assert!(h.state().active_tab().paper.working_orders().is_empty());
    assert_eq!(view(h.state()), LaneView::CandlesOnly);
}

/// The lane's divider keeps its drag with the buy key down: Shift on it
/// rests nothing, on either side of the hairline.
#[test]
fn the_lane_divider_keeps_its_press_with_shift_down() {
    for mode in [TapeMode::Chart, TapeMode::Native] {
        let mut h = tape_app(mode);
        let divider = divider_x(h.state());
        for x in [divider - 2.0, divider + 2.0] {
            let at = at_x(h.state(), x);
            click_with(&mut h, at, egui::Modifiers::SHIFT);
            assert!(
                h.state().active_tab().paper.working_orders().is_empty(),
                "{mode:?}: the divider at {x} is chrome, not a price"
            );
        }
    }
}

/// Over the tape an order line is grabbed and dragged as over candles: the
/// aim stands down near it there, and the press must not fall into a dead
/// band between the two.
#[test]
fn an_order_line_drags_over_the_tape() {
    for mode in [TapeMode::Chart, TapeMode::Only] {
        let mut h = tape_app(mode);
        let at = on_the_tape(h.state());
        click_with(&mut h, at, egui::Modifiers::SHIFT);
        let (_, placed) = the_order(h.state());
        let line = egui::pos2(at.x, row_of(h.state(), placed));
        let lower = line + egui::vec2(0.0, 30.0);
        drag_on(&mut h, line, lower);
        let (_, moved) = the_order(h.state());
        assert_eq!(
            moved,
            // Less the travel that told the pull from a click.
            pointer_price(
                h.state(),
                lower - egui::vec2(0.0, CREATE_DECIDE_THRESHOLD_PX)
            ),
            "{mode:?}: the drag over the tape repriced the order"
        );
    }
}

/// Tape only leaves the candles no width: the order's tag anchors at the
/// plot's right edge, and its ✕ there cancels the order.
#[test]
fn tape_only_cancels_from_the_tag_inside_the_plot() {
    let mut h = tape_app(TapeMode::Only);
    let at = on_the_tape(h.state());
    click_with(&mut h, at, egui::Modifiers::SHIFT);
    let (_, placed) = the_order(h.state());
    let chart = plot(h.state());
    let y = row_of(h.state(), placed);
    let center = quantick_paper::desk::geometry::clamp_tag_center(y, chart.top(), chart.bottom());
    let cross = quantick_paper::desk::geometry::close_button_rect(chart.right(), center).center();
    let cross = egui::pos2(cross.x, cross.y);
    assert!(chart.contains(cross), "the ✕ sits on the plot");
    move_with(&mut h, cross, egui::Modifiers::NONE);
    click_with(&mut h, cross, egui::Modifiers::NONE);
    assert!(
        h.state().active_tab().paper.working_orders().is_empty(),
        "the ✕ where it is painted cancels the order"
    );
}

/// The lane divider's x on the flow pane.
fn divider_x(app: &QuantickApp) -> f32 {
    let divider = app.active_tab().flow_pane.frame.lane_divider_x;
    divider.expect("a tape lane on the flow pane")
}

/// Arm the ticket's sell limit: a level above the mark is a price it takes.
fn arm_a_sell(app: &mut QuantickApp) {
    app.active_tab_mut().paper.arm_for_tests(
        quantick_engine::Side::Sell,
        quantick_trading::EntryKind::Limit,
    );
}

/// The divider's lane-side half resizes the lane under an armed ticket and
/// over an order line alike: the drag rests nothing and grabs nothing.
#[test]
fn the_lane_divider_resizes_under_an_armed_ticket_and_over_a_line() {
    for armed in [false, true] {
        let mut h = tape_app(TapeMode::Chart);
        let at = on_the_tape(h.state());
        click_with(&mut h, at, egui::Modifiers::ALT);
        let (_, price) = the_order(h.state());
        if armed {
            arm_a_sell(h.state_mut());
        }
        let before = divider_x(h.state());
        let grip = egui::pos2(before + 2.0, at.y);
        let to = grip + egui::vec2(40.0, 0.0);
        step_events(&mut h, press_at(grip, true));
        assert!(
            !h.state().active_tab().paper.gesture_active(),
            "armed {armed}: the press on the divider grabbed the line"
        );
        let held = vec![egui::Event::PointerMoved(grip + egui::vec2(20.0, 0.0))];
        let moved = vec![egui::Event::PointerMoved(to)];
        step_with(&mut h, [held, moved, press_at(to, false), vec![]]);
        assert_eq!(
            the_order(h.state()).1,
            price,
            "armed {armed}: one order, where it was"
        );
        assert!(
            (divider_x(h.state()) - before).abs() > 1.0,
            "armed {armed}: the drag resized the lane"
        );
    }
}

/// A closed side's rail is chrome like the divider: Shift on it rests
/// nothing. Closed candles leave the aim the tape, and a closed tape leaves
/// it the candles, each resting at the pointer's price.
#[test]
fn a_fold_rail_is_chrome_and_the_open_side_still_aims() {
    use quantick_orderflow::LaneFold;
    for fold in [LaneFold::Candles, LaneFold::Tape] {
        let mut h = tape_app(TapeMode::Chart);
        h.state_mut()
            .active_tab_mut()
            .tape_mut()
            .set_lane_fold(fold);
        h.step();
        let chart = plot(h.state());
        let rail = match fold {
            LaneFold::Candles => chart.left() + 4.0,
            _ => chart.right() - 4.0,
        };
        let on_rail = at_x(h.state(), rail);
        click_with(&mut h, on_rail, egui::Modifiers::SHIFT);
        assert!(
            h.state().active_tab().paper.working_orders().is_empty(),
            "{fold:?}: the rail is chrome, not a price"
        );
        let at = at_x(h.state(), chart.center().x);
        let price = pointer_price(h.state(), at);
        click_with(&mut h, at, egui::Modifiers::SHIFT);
        let order = (quantick_engine::Side::Buy, price);
        assert_eq!(the_order(h.state()), order, "{fold:?}: the open side aims");
    }
}
