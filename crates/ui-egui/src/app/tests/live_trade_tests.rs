use super::*;
use quantick_chart_interaction::live_trade_plan::LiveTradeStage;
use quantick_session::pane_live_trade::drawing_region;

// The unchanged force-bar integration fixture's region, parameters and prints.
fn armed_app() -> (
    QuantickApp,
    mpsc::Sender<FeedEvent>,
    quantick_drawings::DrawingId,
) {
    let (mut app, events, _commands, _book) = test_app();
    let rectangle = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "rectangle")
        .unwrap();
    let pane = &mut app.active_tab_mut().flow_pane;
    pane.drawings.place(rectangle, ChartPoint::at(0.0, 100.0));
    pane.drawings.place(rectangle, ChartPoint::at(30.0, 110.0));
    let drawing = pane.drawings.items()[0].id;
    let mut form =
        quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Buy);
    form.window = 3;
    form.min_range = "0".to_owned();
    app.runtime
        .tabs
        .runtime_mut(app.runtime.tabs.active_index())
        .arm_strategy_instance(
            &mut *app.audio.alerts,
            PaneSide::Flow,
            drawing,
            &form,
            "test BF".to_owned(),
        )
        .unwrap();
    (app, events, drawing)
}

fn print(id: u64, price: &str) -> quantick_engine::Trade {
    quantick_engine::Trade {
        agg_id: id,
        timestamp_ms: 1_700_000_000_000 + id as i64 * 100,
        price: Decimal::from_str_exact(price).unwrap(),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    }
}

fn scenario() -> Vec<quantick_engine::Trade> {
    let mut trades = Vec::new();
    for (open, close) in [
        ("100", "101"),
        ("101", "102"),
        ("102", "103"),
        ("103", "107"),
    ] {
        for _ in 0..49 {
            trades.push(print(trades.len() as u64 + 1, open));
        }
        trades.push(print(trades.len() as u64 + 1, close));
    }
    trades.push(print(201, "107.5"));
    trades
}

fn ingest(app: &mut QuantickApp, trades: &[quantick_engine::Trade]) {
    for trade in trades {
        app.active_tab_mut()
            .ingest_live_trade_at(trade, trade.timestamp_ms);
    }
}

fn position(app: &QuantickApp) -> Option<quantick_trading::Position> {
    app.active_tab().paper.account().venue().position().cloned()
}

#[test]
fn live_trade_mutant_fills_on_the_trigger_print_instead_of_the_next_print() {
    let mut trades = scenario();
    // The original flat trigger leaves mark103, equal to its stop: an early
    // strategy would be refused before filling. Keep identical bar OHLC but
    // make the prior mark104 so this mutant isolates the fill-order hazard.
    trades[198].price = Decimal::from_str_exact("104").unwrap();
    let (mut canonical, _events, _) = armed_app();
    let (mut mutant, _events, _) = armed_app();
    ingest(&mut canonical, &trades[..199]);
    ingest(&mut mutant, &trades[..199]);
    assert!(position(&canonical).is_none());
    assert!(position(&mutant).is_none());
    assert_eq!(
        canonical.active_tab().paper.account().mark_price(),
        Some(trades[198].price)
    );
    assert_eq!(
        mutant.active_tab().paper.account().mark_price(),
        Some(trades[198].price)
    );

    ingest(&mut canonical, &trades[199..200]);
    let bar = canonical
        .active_tab()
        .flow_pane
        .series
        .state
        .bars()
        .last()
        .unwrap();
    assert_eq!(
        (bar.open, bar.low, bar.close, bar.high),
        (
            Decimal::from_str_exact("103").unwrap(),
            Decimal::from_str_exact("103").unwrap(),
            Decimal::from_str_exact("107").unwrap(),
            Decimal::from_str_exact("107").unwrap()
        )
    );
    mutant.active_tab_mut().ingest_live_trade_test_order(
        &trades[199],
        [
            LiveTradeStage::PaneTrades,
            LiveTradeStage::StrategyEvaluation,
            LiveTradeStage::PaperTrade,
        ],
    );
    assert!(
        !canonical.active_tab().paper.is_flat(),
        "the trigger queued an order"
    );
    assert!(
        position(&canonical).is_none(),
        "the triggering print was already consumed"
    );
    let early = position(&mutant).expect("the invalid order lets the trigger fill its own order");
    assert_eq!(
        (early.opened_agg_id, early.opened_ms, early.avg_price),
        (
            200,
            trades[199].timestamp_ms,
            Decimal::from_str_exact("107").unwrap()
        )
    );

    ingest(&mut canonical, &trades[200..]);
    let correct = position(&canonical).expect("the next real print fills the queued order");
    assert_eq!(
        (correct.opened_agg_id, correct.opened_ms, correct.avg_price),
        (
            201,
            trades[200].timestamp_ms,
            Decimal::from_str_exact("107.5").unwrap()
        )
    );
    assert_ne!(early.opened_ms, correct.opened_ms);
    assert_ne!(early.avg_price, correct.avg_price);
}

/// A strategy armed on a stacked context chart trades like one armed on the
/// flow chart: the tab queues that pane's closes, and the paper account
/// receives the entry its force bar asks for.
#[test]
fn armed_strategy_on_a_stacked_pane_reaches_paper() {
    let (mut app, _events, _commands, _book) = test_app();
    app.active_tab_mut()
        .set_layout(quantick_workspace::canvas_layout::CanvasLayout::TimeAndFlow);
    let mut h = app_harness(app, TEST_WINDOW);
    let app = h.state_mut();
    let side = PaneSide::Time(0);
    let spec = *app.active_tab().flow_pane.series.state.spec();
    app.active_tab_mut().pane_mut(side).set_spec(spec);
    app.active_tab_mut().apply_spec_changes();
    let rectangle = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "rectangle")
        .unwrap();
    let pane = app.active_tab_mut().pane_mut(side);
    pane.drawings.place(rectangle, ChartPoint::at(0.0, 100.0));
    pane.drawings.place(rectangle, ChartPoint::at(30.0, 110.0));
    let drawing = pane.drawings.items()[0].id;
    let mut form =
        quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Buy);
    form.window = 3;
    form.min_range = "0".to_owned();
    app.runtime
        .tabs
        .runtime_mut(app.runtime.tabs.active_index())
        .arm_strategy_instance(
            &mut *app.audio.alerts,
            side,
            drawing,
            &form,
            "BF".to_owned(),
        )
        .unwrap();
    let flow = app.active_tab().flow_pane.id;
    assert!(
        (app.active_tab().core.market.strategies.anchors(flow))
            .is_none_or(|anchors| anchors.is_empty()),
        "the strategy rides the stacked chart alone"
    );

    let trades = scenario();
    ingest(app, &trades[..200]);
    assert!(
        !app.active_tab().paper.is_flat(),
        "the stacked chart's force bar queued the entry"
    );
    ingest(app, &trades[200..]);
    let opened = position(app).expect("the next print fills the entry");
    assert_eq!(opened.opened_agg_id, 201);
}

#[test]
fn live_trade_resume_does_not_evaluate_a_new_force_bar() {
    let trades = scenario();
    let (mut app, events, drawing) = armed_app();
    ingest(&mut app, &trades[..150]);
    // The first actual drain settles launch's deferred reanchor. This anchor
    // names the first real bar; an undated anchor would instead keep its
    // distance beyond the original empty series and exclude the trigger.
    let mut times = [Some(trades[0].timestamp_ms), None].into_iter();
    app.active_tab_mut()
        .flow_pane
        .drawings
        .restamp(0, |point| point.time_ms = times.next().flatten());
    assert!(
        drawing_region(&app.active_tab().flow_pane.drawings, drawing, 3)
            .unwrap()
            .1
    );
    app.active_tab_mut()
        .link
        .seams
        .arm(Some(trades[149].timestamp_ms));
    events
        .blocking_send(FeedEvent::Backfilled(trades[149..200].to_vec()))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    assert_eq!(app.active_tab().flow_pane.series.state.bars().len(), 4);
    assert!(
        drawing_region(&app.active_tab().flow_pane.drawings, drawing, 3)
            .unwrap()
            .1
    );
    assert!(
        app.active_tab().paper.is_flat(),
        "no strategy command comes from resumed history"
    );
    assert!(position(&app).is_none());
    ingest(&mut app, &trades[200..]);
    assert!(
        !app.active_tab().paper.is_flat(),
        "the next ordinary trade runs the queued bar evaluation"
    );
    assert!(
        position(&app).is_none(),
        "evaluation still follows paper consumption"
    );
    assert!(matches!(
        app.active_tab()
            .anchors_on(crate::pane::PaneSide::Flow)
            .expect("the pane has held a strategy")
            .for_drawing(drawing)
            .unwrap()
            .armed
            .state(),
        quantick_strategy::ArmedState::Fired { .. }
    ));
}

/// Finding (blocker): a reconnect refill's prints went out as live, so a
/// resting order filled at a price nobody could have traded, a strategy
/// fired on a bar that closed while the terminal was away, and the outage
/// read as this feed's latency. A refill is history: bars and the mark.
#[test]
fn a_refill_feeds_the_bars_and_the_mark_never_a_fill_a_strategy_or_the_latency() {
    use quantick_sources::config::{BackfillState, TapeBackfill};
    let trades = scenario();
    let (mut app, events, drawing) = armed_app();
    ingest(&mut app, &trades[..150]);
    // Settles the anchor as the resume test does, so the hole's bar is in
    // the strategy's region and would fire it if handed over.
    let mut times = [Some(trades[0].timestamp_ms), None].into_iter();
    app.active_tab_mut()
        .flow_pane
        .drawings
        .restamp(0, |point| point.time_ms = times.next().flatten());
    assert!(
        drawing_region(&app.active_tab().flow_pane.drawings, drawing, 3)
            .unwrap()
            .1
    );
    let latency = app.active_tab().link.latest_trade_latency_ms;
    let report = TapeBackfill {
        from_ms: trades[149].timestamp_ms,
        to_ms: trades[199].timestamp_ms,
        state: BackfillState::Filling,
        received: 50,
    };
    events
        .blocking_send(FeedEvent::RefillStatus(report))
        .unwrap();
    events
        .blocking_send(FeedEvent::Refilled(trades[150..200].to_vec()))
        .unwrap();
    events
        .blocking_send(FeedEvent::RefillStatus(TapeBackfill {
            state: BackfillState::Filled,
            ..report
        }))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);

    let tab = app.active_tab();
    assert_eq!(
        tab.flow_pane.series.state.bars().len(),
        4,
        "the hole builds bars"
    );
    assert_eq!((tab.link.live_trades, tab.core.history_trades), (150, 50));
    assert_eq!(
        tab.paper.account().mark_price(),
        Some(trades[199].price),
        "the mark moves"
    );
    assert!(tab.paper.is_flat(), "no strategy command from the hole");
    assert!(position(&app).is_none(), "nothing fills against the hole");
    assert_eq!(
        tab.link.latest_trade_latency_ms, latency,
        "no arrival reading"
    );
    assert!(
        tab.core.market.pending_alarms().is_empty(),
        "no alarm sounds"
    );

    // The next live print does not evaluate the bar the hole closed, where
    // the resume path's queued evaluation would.
    ingest(&mut app, &trades[200..]);
    assert!(
        app.active_tab().paper.is_flat(),
        "a bar closed inside the hole never reaches the strategy"
    );
    assert!(position(&app).is_none());
}

/// Finding (B0 review, blocker): the drains stamped prints with the tick's
/// start, so a print that landed after it read a negative delay and every
/// drain-time sample also counted the frame and each earlier tab's drain.
/// A tab's drain is told the time it begins, and its ages are judged there.
#[test]
fn a_drain_stamps_its_prints_with_the_time_told_at_its_start_not_the_tick() {
    let (mut app, events, _commands, _book) = test_app();
    let tick_ms = 1_000_000;
    app.active_tab_mut().core.now.wall_ms = tick_ms;
    let print = quantick_engine::Trade {
        timestamp_ms: tick_ms + 20,
        ..trade(1)
    };
    events
        .blocking_send(FeedEvent::LiveBatch(vec![print]))
        .unwrap();
    quantick_shell_runtime::metrics::pin_wall_clock(Some(tick_ms + 50));
    app.drain_tabs();
    quantick_shell_runtime::metrics::pin_wall_clock(None);

    let tab = app.active_tab();
    assert_eq!(tab.core.now.wall_ms, tick_ms + 50, "told at drain begin");
    assert_eq!(
        tab.link.latest_trade_latency_ms,
        Some(30),
        "stamped at drain begin, never before the print"
    );
    assert_eq!(tab.tape_age_at(tab.core.now.wall_ms), Some(30));
}
