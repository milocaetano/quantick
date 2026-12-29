//! Order entry and dragging while the two sides differ: an indicator pane
//! takes height from the trail alone, so the same row is a different price on
//! each side. An order is always priced by the side the hand started on.
use super::*;
use quantick_engine::Side;
use quantick_orderflow::LaneSide;
use quantick_paper::desk::geometry::CREATE_DECIDE_THRESHOLD_PX;

/// A flow pane with the tape beside its candles and one indicator pane under
/// them, marked by one live print at 100.05.
fn split_app() -> AppHarness {
    let (mut app, _commands) = app_with_history(200);
    switch_layer(&mut app, ChartLayer::TapeChart, true);
    add_pane_indicator(&mut app, "cvd", (0..200).map(f64::from).collect());
    let live = quantick_engine::Trade {
        price: Decimal::new(10005, 2),
        ..trade(201)
    };
    app.active_tab_mut()
        .ingest_live_trade_at(&live, live.timestamp_ms);
    app_harness(app, TEST_WINDOW)
}

/// `side`'s chart as the last frame laid it out.
fn chart(app: &QuantickApp, side: LaneSide) -> egui::Rect {
    let pane = &app.active_tab().flow_pane;
    let whole = crate::scene_painter::flow_rect(pane_chart(app, PaneSide::Flow));
    crate::scene_painter::EguiRect::egui(pane.frame.sides.rect(whole, side))
}

/// The price `side`'s own scale reads at row `y`, snapped to the tick.
fn price(app: &QuantickApp, side: LaneSide, y: f32) -> Decimal {
    let pane = &app.active_tab().flow_pane;
    let auto = pane.frame.auto_range.expect("fitted");
    let own = chart(app, side);
    let (low, high) = pane.price_view_of(side).resolve(auto);
    let scale = PriceScale::from_range(low, high, own.top(), own.bottom());
    app.active_tab().paper.account().snap(scale.price_at(y))
}

/// The row an order at `price` paints on `side`.
fn row(app: &QuantickApp, side: LaneSide, price: Decimal) -> f32 {
    let price = rust_decimal::prelude::ToPrimitive::to_f64(&price).expect("a price");
    let pane = &app.active_tab().flow_pane;
    let own = chart(app, side);
    let (low, high) = (pane.price_view_of(side)).resolve(pane.frame.auto_range.expect("fitted"));
    PriceScale::from_range(low, high, own.top(), own.bottom()).y(price)
}

fn resting(app: &QuantickApp) -> Vec<(Side, Decimal)> {
    let orders = app.active_tab().paper.working_orders().iter();
    Vec::from_iter(orders.map(|order| (order.side, order.price.expect("a resting order"))))
}

/// The middle of `side`'s chart, at row `y`.
fn over(app: &QuantickApp, side: LaneSide, y: f32) -> egui::Pos2 {
    egui::pos2(chart(app, side).center().x, y)
}

#[test]
fn the_tape_is_taller_than_the_trail_and_its_prices_differ() {
    let h = split_app();
    let [trail, tape] = [LaneSide::Trail, LaneSide::Tape].map(|side| chart(h.state(), side));
    assert!(tape.height() > trail.height() + 20.0, "{trail:?} {tape:?}");
    assert!(trail.right() < tape.left(), "the trail's gutter between");
    let y = trail.top() + trail.height() * 0.25;
    let [a, b] = [LaneSide::Trail, LaneSide::Tape].map(|side| price(h.state(), side, y));
    assert_ne!(a, b, "one row, two prices");
}

#[test]
fn a_press_on_each_side_rests_at_the_price_its_own_side_shows() {
    let mut wrong = vec![];
    let hands = [
        (egui::Modifiers::SHIFT, Side::Buy),
        (egui::Modifiers::ALT, Side::Sell),
    ];
    for side in [LaneSide::Trail, LaneSide::Tape] {
        for (keys, hand) in hands {
            let mut h = split_app();
            let y = chart(h.state(), LaneSide::Trail).top() + 90.0;
            let at = over(h.state(), side, y);
            let want = price(h.state(), side, y);
            move_with(&mut h, at, keys);
            click_with(&mut h, at, keys);
            if resting(h.state()) != vec![(hand, want)] {
                wrong.push(format!(
                    "{side:?} {keys:?}: {:?} for {want}",
                    resting(h.state())
                ));
            }
        }
    }
    assert_eq!(wrong, [""; 0]);
}

/// Below the trail's chart stand its panes on the left, and the tape goes on
/// on the right.
#[test]
fn a_row_under_the_trail_orders_on_the_tape_and_never_on_the_panes() {
    let mut h = split_app();
    let trail = chart(h.state(), LaneSide::Trail);
    let y = trail.bottom() + 25.0;
    let on_pane = over(h.state(), LaneSide::Trail, y);
    click_with(&mut h, on_pane, egui::Modifiers::SHIFT);
    assert_eq!(resting(h.state()), [], "the indicator pane takes no order");
    let at = over(h.state(), LaneSide::Tape, y);
    let want = price(h.state(), LaneSide::Tape, y);
    move_with(&mut h, at, egui::Modifiers::SHIFT);
    click_with(&mut h, at, egui::Modifiers::SHIFT);
    assert_eq!(resting(h.state()), [(Side::Buy, want)]);
}

#[test]
fn the_trails_gutter_and_the_divider_take_no_order() {
    let mut h = split_app();
    let [trail, tape] = [LaneSide::Trail, LaneSide::Tape].map(|side| chart(h.state(), side));
    let y = trail.top() + 90.0;
    for x in [
        trail.right() + 2.0,
        (trail.right() + tape.left()) / 2.0,
        tape.left(),
    ] {
        for keys in [egui::Modifiers::SHIFT, egui::Modifiers::ALT] {
            move_with(&mut h, egui::pos2(x, y), keys);
            click_with(&mut h, egui::pos2(x, y), keys);
            assert_eq!(resting(h.state()), [], "{x} {keys:?}");
        }
    }
}

/// An order rested on one side and pulled from its line there, released over
/// the other side: the price comes from the side the line was taken on.
#[test]
fn a_line_dragged_across_the_divider_keeps_the_side_it_was_taken_on() {
    for (taken, released) in [
        (LaneSide::Tape, LaneSide::Trail),
        (LaneSide::Trail, LaneSide::Tape),
    ] {
        let mut h = split_app();
        let y = chart(h.state(), LaneSide::Trail).top() + 90.0;
        let at = over(h.state(), taken, y);
        move_with(&mut h, at, egui::Modifiers::SHIFT);
        click_with(&mut h, at, egui::Modifiers::SHIFT);
        let placed = resting(h.state())[0].1;
        let line = over(h.state(), taken, row(h.state(), taken, placed));
        let lower = over(h.state(), released, line.y + 40.0);
        drag_on(&mut h, line, lower);
        let end = lower.y - CREATE_DECIDE_THRESHOLD_PX;
        let [own, other] = [taken, released].map(|side| price(h.state(), side, end));
        assert_ne!(own, other, "{taken:?}: the sides differ here");
        assert_eq!(
            resting(h.state()),
            [(Side::Buy, own)],
            "{taken:?} to {released:?}"
        );
    }
}

/// The indicator pane takes room from the trail alone.
#[test]
fn an_indicator_pane_leaves_the_tapes_rectangle_alone() {
    let (mut app, _commands) = app_with_history(200);
    switch_layer(&mut app, ChartLayer::TapeChart, true);
    let mut h = app_harness(app, TEST_WINDOW);
    let without = chart(h.state(), LaneSide::Tape);
    add_pane_indicator(h.state_mut(), "cvd", (0..200).map(f64::from).collect());
    h.run_steps(2);
    let tape = chart(h.state(), LaneSide::Tape);
    assert_eq!(
        (tape.top(), tape.bottom()),
        (without.top(), without.bottom())
    );
    assert!(chart(h.state(), LaneSide::Trail).bottom() < tape.bottom() - 20.0);
}
