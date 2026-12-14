//! Tape only frames its prices like the tape beside the candles. Trader
//! 2026-11-03, live BTCUSDT: a few cents of recent prints filled the whole
//! tape-only pane. The fit and the gutter's flip are
//! `quantick_chart::price_axis_fit`'s tests; these check the pane hands it
//! the beside view's candles and strip.
use super::*;

/// Turn tape only `on` or off, and let two frames lay it out.
fn tape_only(h: &mut AppHarness, on: bool) {
    let tape = h.state_mut().active_tab_mut().tape_mut();
    tape.switch_layer(quantick_layers::OrderflowSwitch::TapeOnly, on);
    h.run_steps(2);
    assert_eq!(
        h.state().active_tab().tape().cached_config().tape_only(),
        on
    );
}

fn auto_range(h: &AppHarness) -> (f64, f64) {
    h.state()
        .active_tab()
        .flow_pane
        .frame
        .auto_range
        .expect("fitted")
}

/// A print of the narrow tape. With a `spike`, that trade prints at 150 and the
/// ones after it come ten minutes later, so the tape holds none from before.
fn narrow_trade(agg_id: u64, spike: Option<u64>) -> quantick_engine::Trade {
    let mut trade = trade(agg_id);
    trade.price = Decimal::from(101) + Decimal::new((agg_id % 2) as i64, 1);
    if let Some(spike) = spike {
        if agg_id == spike {
            trade.price = Decimal::from(150);
        }
        if agg_id > spike {
            trade.timestamp_ms += 600_000;
        }
    }
    trade
}

/// A native split with the live strip on the trail, its lane at `share` and a
/// spike at trade `spike`, drawn beside the candles.
fn spiked_app(spike: Option<u64>, share: f32) -> AppHarness {
    let (mut app, _commands) = app_with_history(200);
    let tab = app.active_tab_mut();
    assert!(tab.tape_mut().apply_preset("mini index regions", false));
    tab.tape_mut()
        .edit_config(|config| config.live_lane.width_share = share);
    let mut effects = Default::default();
    tab.flow_pane
        .set_layer_visible(ChartLayer::LiveStrip, true, &mut effects);
    for agg_id in 201..=400 {
        let trade = narrow_trade(agg_id, spike);
        tab.ingest_live_trade_at(&trade, trade.timestamp_ms);
    }
    let mut h = app_harness(app, TEST_WINDOW);
    h.state_mut().active_tab_mut().tape_mut().flush_for_test();
    h.step();
    let frame = &h.state().active_tab().flow_pane.frame;
    let (candles, divider) = (frame.candles_right, frame.lane_divider_x);
    let strip = candles
        .zip(divider)
        .is_some_and(|(candles, divider)| candles < divider);
    assert!(
        strip,
        "the strip stands on the trail: {candles:?} {divider:?}"
    );
    h
}

/// The trade whose candle stands just left of the beside view's candles at
/// the default share, its strip on.
fn trade_left_of_the_beside_window() -> u64 {
    let h = spiked_app(None, quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE);
    let pane = &h.state().active_tab().flow_pane;
    let chart = pane.frame.chart_rect.expect("laid out").egui();
    let width = pane.frame.candles_right.expect("candles") - chart.left();
    let total = pane.series.state.bars().len() + usize::from(pane.series.state.partial().is_some());
    let (start, _) = pane.model.viewport.visible_range(width, total);
    let left = &pane.series.state.bars()[start - 1];
    u64::try_from((left.open_time - 1_000) / 100).expect("a fixture trade")
}

/// Review of #757: tape only measured the candles without the strip the beside
/// view stands on its trail, about 84 px more, and fitted a spike the beside
/// view never shows.
#[test]
fn tape_only_leaves_out_the_spike_the_strip_hides_beside() {
    let spike = trade_left_of_the_beside_window();
    let share = quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE;
    let mut h = spiked_app(Some(spike), share);
    let beside = auto_range(&h);
    assert!(beside.1 < 150.0, "beside leaves the spike out: {beside:?}");
    tape_only(&mut h, true);
    assert_eq!(auto_range(&h), beside, "and so does tape only");
}

/// Every way back beside the candles opens at the default share, so tape only
/// fits against that view, whatever share the tape had before.
#[test]
fn tape_only_fits_the_beside_view_it_returns_to() {
    let spike = trade_left_of_the_beside_window();
    let mut h = spiked_app(Some(spike), 0.2);
    let narrow_tape = auto_range(&h);
    assert!(
        narrow_tape.1 > 150.0,
        "a narrower tape shows the spike: {narrow_tape:?}"
    );
    tape_only(&mut h, true);
    let alone = auto_range(&h);
    assert!(alone.1 < 150.0, "tape only leaves it out: {alone:?}");
    tape_only(&mut h, false);
    let lane = &h.state().active_tab().tape().cached_config().live_lane;
    assert_eq!(
        lane.width_share,
        quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE
    );
    assert_eq!(auto_range(&h), alone, "the beside view it returned to");
}
