use super::*;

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
