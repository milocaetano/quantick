//! The opt-in candle overlay uses the context pane's own exact ladders.
use super::*;
use quantick_engine::{BarFootprint, Side, Trade};

fn print(id: u64, timestamp_ms: i64, price: i64, quantity: i64, side: Side) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms,
        price: Decimal::from(price),
        quantity: Decimal::from(quantity),
        side,
    }
}

type Fixture<D> = (D, mpsc::Sender<FeedEvent>, mpsc::Receiver<FeedCommand>);

/// Twenty one-lot buys five apart, split beside the flow pane, no frame yet.
fn context_app() -> Fixture<QuantickApp> {
    let (mut app, events, commands, _book) = test_app();
    let prints = (0..20)
        .map(|index| {
            print(
                index + 1,
                1_000 + index as i64,
                100 + 5 * index as i64,
                1,
                Side::Buy,
            )
        })
        .collect();
    events.try_send(FeedEvent::Backfilled(prints)).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    (app, events, commands)
}

/// The left context pane on tick(4) bars with its footprint off.
fn tick_four(app: &mut QuantickApp) {
    use quantick_engine::bar_selection::{BarInputAvailability, SelectionCommand};
    let tab = app.active_tab_mut();
    let tick = SelectionCommand::Replace(BarSpec::Tick(4).into());
    tab.time_panes[0]
        .spec
        .update(tick, BarInputAvailability::PRINTS)
        .unwrap();
    tab.apply_spec_changes();
    tab.apply_spec_changes();
    tab.time_panes[0].set_layer_visible(ChartLayer::Footprint, false, &mut Default::default());
}

/// The frame after [`tick_four`] applied it.
fn assert_tick_four(app: &QuantickApp) {
    let state = &app.active_tab().time_panes[0].series.state;
    assert_eq!(state.spec(), &BarSpec::Tick(4));
    assert_eq!(state.tape_price_step(), Some(Decimal::from(5)));
}

pub(super) fn context_fixture(ctx: &egui::Context) -> Fixture<QuantickApp> {
    let (mut app, events, commands) = context_app();
    run_frame(&mut app, ctx);
    run_frame(&mut app, ctx);
    tick_four(&mut app);
    run_frame(&mut app, ctx);
    assert_tick_four(&app);
    // The book worker adopts its auto-sized capture bucket off-thread; land
    // that publication, on a pinned clock, before any test reads the tape's
    // configuration.
    pin_frame_clock(ctx);
    for _ in 0..2 {
        settle_workers(&mut app);
        run_frame(&mut app, ctx);
    }
    (app, events, commands)
}

/// [`context_fixture`] under kittest.
pub(super) fn context_harness() -> Fixture<AppHarness> {
    let (app, events, commands) = context_app();
    let mut h = app_harness(app, TEST_WINDOW);
    tick_four(h.state_mut());
    h.step();
    assert_tick_four(h.state());
    settled_frame(&mut h);
    (h, events, commands)
}

fn candle_ink(output: &egui::FullOutput, chart: egui::Rect) -> Vec<egui::Shape> {
    output
        .shapes
        .iter()
        .filter(|shape| shape.clip_rect == chart)
        .filter(|shape| {
            matches!(
                shape.shape,
                egui::Shape::Rect(_) | egui::Shape::LineSegment { .. }
            )
        })
        .map(|shape| shape.shape.clone())
        .collect()
}

fn circle_at(output: &egui::FullOutput, point: egui::Pos2) -> bool {
    output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Circle(circle)
        if circle.center.distance(point) < 0.01 && circle.radius > 0.0 && circle.radius <= 4.0 && circle.fill.a() <= 100))
}

fn row_totals(ladder: &BarFootprint) -> (Decimal, Decimal, u64) {
    ladder
        .levels()
        .values()
        .fold((Decimal::ZERO, Decimal::ZERO, 0), |sum, level| {
            (
                sum.0 + level.buy,
                sum.1 + level.sell,
                sum.2 + level.trade_count,
            )
        })
}

#[test]
fn candle_aggression_opt_in_preserves_candles_and_the_right_tape() {
    let (mut h, _events, _commands) = context_harness();
    let layer = ChartLayer::CandleAggression;
    let app = h.state();
    for (pane, _) in app.active_tab().panes() {
        assert!(
            !pane.layer_switched_on(layer, &app.runtime.style),
            "ordinary/BTC defaults stay off"
        );
    }
    // Ink and tape configuration are both read at this settled state.
    settle_workers(h.state_mut());
    h.step();
    let before = h.output().clone();
    let app = h.state_mut();
    let left = &app.active_tab().time_panes[0];
    assert!(
        left.series.state.bar_footprints().is_empty(),
        "no consumer allocates ladders yet"
    );
    let chart = left.frame.chart_rect.unwrap().egui();
    let ink = candle_ink(&before, chart);
    assert!(!ink.is_empty(), "the test observes actual candle paint");
    let tape = format!("{:?}", app.active_tab().tape().cached_config());
    app.active_tab_mut().time_panes[0].set_layer_visible(layer, true, &mut Default::default());
    h.step();
    let after = h.output().clone();
    // Anything the toggle sent the book worker is published before the
    // right tape is compared, so a change it caused cannot hide in flight.
    let app = h.state_mut();
    settle_workers(app);
    let left = &app.active_tab().time_panes[0];
    assert!(
        left.orderflow.is_none(),
        "context panes never acquire a book worker"
    );
    assert_eq!(left.series.state.bar_footprints().len(), 5);
    assert!(!left.layer_switched_on(ChartLayer::Footprint, &app.runtime.style));
    assert_eq!(
        candle_ink(&after, chart),
        ink,
        "accumulation cannot invoke footprint candle dressing"
    );
    assert_eq!(
        format!("{:?}", app.active_tab().tape().cached_config()),
        tape
    );
    assert!(
        !app.active_tab()
            .flow_pane
            .layer_switched_on(layer, &app.runtime.style)
    );
    app.active_tab_mut().time_panes[0].set_layer_visible(layer, false, &mut Default::default());
    h.step();
    assert!(
        h.state().active_tab().time_panes[0]
            .series
            .state
            .bar_footprints()
            .is_empty(),
        "the last consumer releases the ladders"
    );
}

#[test]
fn candle_aggression_keeps_same_millisecond_tick_ownership_and_current_partial() {
    let (mut h, events, _commands) = context_harness();
    h.state_mut().active_tab_mut().time_panes[0].set_layer_visible(
        ChartLayer::CandleAggression,
        true,
        &mut Default::default(),
    );
    h.step();
    for (id, price, quantity, side) in [
        (21, 120, 1, Side::Buy),
        (22, 125, 2, Side::Sell),
        (23, 130, 3, Side::Buy),
        (24, 135, 4, Side::Sell),
        (25, 140, 9, Side::Buy),
    ] {
        events
            .try_send(FeedEvent::Live(print(id, 10_000, price, quantity, side)))
            .unwrap();
    }
    h.step();
    let state = &h.state().active_tab().time_panes[0].series.state;
    assert_eq!(state.bars().len(), 6);
    assert_eq!(
        row_totals(&state.bar_footprints()[5]),
        (Decimal::from(4), Decimal::from(6), 4)
    );
    assert_eq!(
        row_totals(state.partial_footprint().unwrap()),
        (Decimal::from(9), Decimal::ZERO, 1)
    );
    // The next print remains in that forming bar. No bar-close refresh may
    // rescue a renderer that accidentally reads the throttled ladder snapshot.
    events
        .try_send(FeedEvent::Live(print(26, 10_000, 145, 16, Side::Buy)))
        .unwrap();
    h.step();
    let (output, left) = (h.output(), &h.state().active_tab().time_panes[0]);
    assert_eq!(
        row_totals(left.series.state.partial_footprint().unwrap()),
        (Decimal::from(25), Decimal::ZERO, 2)
    );
    let chart = left.frame.chart_rect.unwrap().egui();
    let range = left.price_view.resolve(left.frame.auto_range.unwrap());
    let scale = PriceScale::from_range(range.0, range.1, chart.top(), chart.bottom());
    let x = left.model.viewport.x_center(6, chart.right(), left.slots());
    assert!(
        circle_at(output, egui::pos2(x, scale.y(143.2))),
        "this frame paints the forming candle's exact quantity-weighted price: (9*140 + 16*145)/25"
    );
    for price in [140.0, 145.0] {
        assert!(
            !circle_at(output, egui::pos2(x, scale.y(price))),
            "one candle owns one dot, not one dot per native row"
        );
    }
}

#[test]
fn candle_aggression_paints_after_co_enabled_footprint_plates() {
    let (mut h, _events, _commands) = context_harness();
    let left = &mut h.state_mut().active_tab_mut().time_panes[0];
    left.model.viewport.zoom(5.0);
    left.set_footprint_override(Some(quantick_stores::footprint_config::FootprintConfig {
        style: quantick_stores::footprint_config::FootprintStyle::Split,
        show_numbers: false,
        show_delta_totals: false,
        ..Default::default()
    }));
    for layer in [ChartLayer::Footprint, ChartLayer::CandleAggression] {
        left.set_layer_visible(layer, true, &mut Default::default());
    }
    h.run_steps(2);
    let output = h.output();
    let chart = h.state().active_tab().time_panes[0]
        .frame
        .chart_rect
        .unwrap()
        .egui();
    let mut witnessed = false;
    for (dot_index, shape) in output
        .shapes
        .iter()
        .enumerate()
        .filter(|(_, shape)| shape.clip_rect == chart)
    {
        let egui::Shape::Circle(dot) = &shape.shape else {
            continue;
        };
        if dot.fill.a() != 89 {
            continue;
        }
        for (plate_index, shape) in output
            .shapes
            .iter()
            .enumerate()
            .filter(|(_, shape)| shape.clip_rect == chart)
        {
            if let egui::Shape::Rect(plate) = &shape.shape
                && plate.corner_radius == egui::CornerRadius::same(2)
                && plate.fill != egui::Color32::TRANSPARENT
                && plate.rect.contains(dot.center)
            {
                witnessed = true;
                assert!(
                    plate_index < dot_index,
                    "a footprint plate must never cover an enabled native-price dot"
                );
            }
        }
    }
    assert!(
        witnessed,
        "the fixture must exercise overlapping footprint plates and aggression dots"
    );
}

/// A context header names the bars the pane applies, tick or time alike; time
/// bars bring back no strip of timeframes, only the interval on the control.
#[test]
fn a_context_header_names_the_applied_bars_tick_or_time() {
    let (mut h, _events, _commands) = context_harness();
    h.step();
    let texts = painted_text(h.output());
    assert!(
        texts.iter().any(|text| text.starts_with("Tick · 4")),
        "the left header must report its applied tick bars: {texts:?}"
    );
    assert!(
        !texts.iter().any(|text| text == "1m"),
        "the tick chart must not claim the retained time preset is active"
    );
    let app = h.state_mut();
    app.active_tab_mut().time_panes[0]
        .spec
        .update(
            quantick_engine::bar_selection::SelectionCommand::Replace(BarSpec::Time(60_000).into()),
            quantick_engine::bar_selection::BarInputAvailability::PRINTS,
        )
        .unwrap();
    app.active_tab_mut().apply_spec_changes();
    app.active_tab_mut().apply_spec_changes();
    h.step();
    let texts = painted_text(h.output());
    assert!(
        texts.iter().any(|text| text.starts_with("Time · 1m")),
        "time bars read their interval on the control: {texts:?}"
    );
    assert!(
        !texts.iter().any(|text| text == "5m"),
        "no timeframe strip stands beside it: {texts:?}"
    );
}
