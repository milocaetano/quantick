//! A rectangle drawn on a pane with a strategy armed on it, walked by the
//! tape from trigger to take profit, and disarmed by a timeline reset. Its
//! fills wait for the print after the trigger, and resumed or refilled
//! history moves the bars and the mark but never fires it.

use super::test_support::{Silent, TestTab, tab};
use crate::pane_live_trade::drawing_region;
use quantick_chart_interaction::live_trade_plan::LiveTradeStage;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::{ChartPoint, DrawingId, DrawingTool, RECTANGLE_TOOL_ID};
use quantick_sources::config::{BackfillState, TapeBackfill};
use quantick_sources::feed_event::FeedEvent;
use quantick_strategy::presets::StoredPreset;
use quantick_strategy::{ArmedState, DisarmReason};
use rust_decimal::Decimal;

/// One live buy print at `price` on the tab, numbered by `id`.
fn print(tab: &mut TestTab, id: &mut u64, price: &str) {
    *id += 1;
    let trade = quantick_engine::Trade {
        agg_id: *id,
        timestamp_ms: 1_700_000_000_000 + *id as i64 * 100,
        price: Decimal::from_str_exact(price).unwrap(),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    tab.ingest_live_trade_at(&trade, trade.timestamp_ms);
}

/// One Tick(50) bar: 49 prints at `open`, the fiftieth at `close`.
fn bar(tab: &mut TestTab, id: &mut u64, open: &str, close: &str) {
    for _ in 0..49 {
        print(tab, id, open);
    }
    print(tab, id, close);
}

/// A rectangle from `lo` to `hi` on `side`'s pane, across bars 0 to 30,
/// with `form` armed on it through the same call the dialog makes.
fn armed_region(
    tab: &mut TestTab,
    side: PaneSide,
    lo: f64,
    hi: f64,
    form: &StoredPreset,
) -> DrawingId {
    let rectangle = DrawingTool::by_id(RECTANGLE_TOOL_ID).expect("registered tool");
    let set = &mut tab.pane_mut(side).drawings;
    set.place(rectangle, ChartPoint::at_time(0.0, lo, None));
    set.place(rectangle, ChartPoint::at_time(30.0, hi, None));
    let drawing = set.items().last().expect("the rectangle was placed").id;
    tab.arm_strategy_instance(&mut Silent, side, drawing, form, "test".to_owned())
        .expect("the form compiles and the drawing exists");
    drawing
}

/// The whole semi-automatic loop in one place: a rectangle drawn on the
/// chart, a force-bar strategy armed on it through the same call the
/// dialog makes, and the tape walking the operation from trigger to
/// take profit. The human drew the fence; the machine pulled the
/// trigger; the simulator answered with fills the tape proves.
#[test]
fn an_armed_rectangle_fires_on_the_force_bar_inside_it() {
    let mut tab = tab();
    let mut form = StoredPreset::starting_point(quantick_engine::Side::Buy);
    form.window = 3;
    // The fixture's bodies are 4 points; the elephant floor is off so
    // the test exercises the band, not the floor (which has its own).
    form.min_range = "0".to_owned();
    let drawing = armed_region(&mut tab, PaneSide::Flow, 100.0, 110.0, &form);

    let mut id = 0u64;
    // Three body-1 warmup bars inside the region: quiet, nothing fires.
    bar(&mut tab, &mut id, "100", "101");
    bar(&mut tab, &mut id, "101", "102");
    bar(&mut tab, &mut id, "102", "103");
    assert!(tab.paper.is_flat(), "warmup bars must not fire");

    // The force bar: body 4 against an average of (1+1+4)/3 = 2, closing
    // at 107 inside the region. The command queues on the close — the
    // account is no longer clean (the queued entry counts, which is
    // exactly what stops a second instance stacking on the same bar) —
    // but nothing has filled yet.
    bar(&mut tab, &mut id, "103", "107");
    assert!(
        !tab.paper.is_flat(),
        "the queued entry occupies the account before it fills"
    );
    assert!(
        matches!(
            tab.anchors_on(PaneSide::Flow)
                .expect("the pane has held a strategy")
                .for_drawing(drawing)
                .expect("instance")
                .armed
                .state(),
            ArmedState::Fired { .. }
        ),
        "a market order fills on the *next* print, exactly like a hand"
    );
    // …and the next print fills it.
    print(&mut tab, &mut id, "107.5");
    assert_eq!(
        tab.anchors_on(PaneSide::Flow)
            .expect("the pane has held a strategy")
            .for_drawing(drawing)
            .expect("instance")
            .armed
            .state(),
        &ArmedState::InPosition,
        "the entry met the tape at the print after the trigger"
    );

    // Take profit = close 107 + 1× range 4 = 111: a print at the level
    // closes the operation.
    print(&mut tab, &mut id, "111");
    assert!(
        tab.paper.is_flat(),
        "the projected take profit closed the operation"
    );

    // The completion bar: the one-shot instance walks to done and holds
    // fire forever after.
    for _ in 0..48 {
        print(&mut tab, &mut id, "108");
    }
    let instance = tab
        .anchors_on(PaneSide::Flow)
        .expect("the pane has held a strategy")
        .for_drawing(drawing)
        .expect("the instance still rides the drawing");
    assert_eq!(
        instance.armed.state(),
        &ArmedState::Done,
        "one shot per arming: after the round trip the instance is done"
    );
}

/// The safety sweeps are wired, not just written: a rebuilt timeline
/// disarms every instance with the reset's own reason on the badge.
#[test]
fn a_timeline_reset_disarms_the_armed_instances_by_name() {
    let mut tab = tab();
    let form = StoredPreset::starting_point(quantick_engine::Side::Sell);
    let drawing = armed_region(&mut tab, PaneSide::Flow, 100.0, 110.0, &form);

    tab.reset_market_state(true);

    let instance = tab
        .anchors_on(PaneSide::Flow)
        .expect("the pane has held a strategy")
        .for_drawing(drawing)
        .expect("still attached");
    assert_eq!(
        instance.armed.state(),
        &ArmedState::Disarmed {
            reason: DisarmReason::TimelineReset
        },
        "a judgement armed on the old timeline must not carry into the new one"
    );
}

/// The force-bar fixture as a tape of prints: three quiet bars, a force bar
/// closing at 107 inside the region, then the print after the trigger.
fn force_bar_tape() -> Vec<quantick_engine::Trade> {
    let at = |id: usize, price: &str| quantick_engine::Trade {
        agg_id: id as u64,
        timestamp_ms: 1_700_000_000_000 + id as i64 * 100,
        price: Decimal::from_str_exact(price).unwrap(),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    let mut trades = Vec::new();
    for (open, close) in [
        ("100", "101"),
        ("101", "102"),
        ("102", "103"),
        ("103", "107"),
    ] {
        for _ in 0..49 {
            trades.push(at(trades.len() + 1, open));
        }
        trades.push(at(trades.len() + 1, close));
    }
    trades.push(at(201, "107.5"));
    trades
}

/// A tab with the force-bar buy armed on a flow-pane rectangle from 100 to 110.
fn force_bar_tab() -> (TestTab, DrawingId) {
    let mut tab = tab();
    let mut form = StoredPreset::starting_point(quantick_engine::Side::Buy);
    form.window = 3;
    form.min_range = "0".to_owned();
    let drawing = armed_region(&mut tab, PaneSide::Flow, 100.0, 110.0, &form);
    (tab, drawing)
}

fn ingest(tab: &mut TestTab, trades: &[quantick_engine::Trade]) {
    for trade in trades {
        tab.ingest_live_trade_at(trade, trade.timestamp_ms);
    }
}

fn position(tab: &TestTab) -> Option<quantick_trading::Position> {
    tab.paper.account().venue().position().cloned()
}

/// Whether the region on `drawing` covers bar 3, the fixture's force bar.
fn covers_the_force_bar(tab: &TestTab, drawing: DrawingId) -> bool {
    let region = drawing_region(&tab.flow_pane.drawings, drawing, 3);
    region.expect("the drawing is a region").1
}

/// Date the region's left anchor at the first print, as the first real drain
/// settles it, and check the region covers the force bar.
fn anchor_at_first_print(tab: &mut TestTab, drawing: DrawingId, first_ms: i64) {
    let mut times = [Some(first_ms), None].into_iter();
    (tab.flow_pane.drawings).restamp(0, |point| point.time_ms = times.next().flatten());
    assert!(covers_the_force_bar(tab, drawing));
}

#[test]
fn live_trade_mutant_fills_on_the_trigger_print_instead_of_the_next_print() {
    let mut trades = force_bar_tape();
    // The original flat trigger leaves mark103, equal to its stop: an early
    // strategy would be refused before filling. Keep identical bar OHLC but
    // make the prior mark104 so this mutant isolates the fill-order hazard.
    trades[198].price = Decimal::from_str_exact("104").unwrap();
    let (mut canonical, _) = force_bar_tab();
    let (mut mutant, _) = force_bar_tab();
    ingest(&mut canonical, &trades[..199]);
    ingest(&mut mutant, &trades[..199]);
    assert!(position(&canonical).is_none());
    assert!(position(&mutant).is_none());
    let mark = Some(trades[198].price);
    assert_eq!(canonical.paper.account().mark_price(), mark);
    assert_eq!(mutant.paper.account().mark_price(), mark);

    ingest(&mut canonical, &trades[199..200]);
    let bar = canonical.flow_pane.series.state.bars().last().unwrap();
    let price = |text| Decimal::from_str_exact(text).unwrap();
    assert_eq!(
        (bar.open, bar.low, bar.close, bar.high),
        (price("103"), price("103"), price("107"), price("107"))
    );
    mutant.ingest_live_trade_test_order(
        &trades[199],
        [
            LiveTradeStage::PaneTrades,
            LiveTradeStage::StrategyEvaluation,
            LiveTradeStage::PaperTrade,
        ],
    );
    assert!(!canonical.paper.is_flat(), "the trigger queued an order");
    assert!(
        position(&canonical).is_none(),
        "the triggering print was already consumed"
    );
    let early = position(&mutant).expect("the invalid order lets the trigger fill its own order");
    assert_eq!(
        (early.opened_agg_id, early.opened_ms, early.avg_price),
        (200, trades[199].timestamp_ms, price("107"))
    );

    ingest(&mut canonical, &trades[200..]);
    let correct = position(&canonical).expect("the next real print fills the queued order");
    assert_eq!(
        (correct.opened_agg_id, correct.opened_ms, correct.avg_price),
        (201, trades[200].timestamp_ms, price("107.5"))
    );
    assert_ne!(early.opened_ms, correct.opened_ms);
    assert_ne!(early.avg_price, correct.avg_price);
}

#[test]
fn live_trade_resume_does_not_evaluate_a_new_force_bar() {
    let trades = force_bar_tape();
    let (mut tab, drawing) = force_bar_tab();
    ingest(&mut tab, &trades[..150]);
    anchor_at_first_print(&mut tab, drawing, trades[0].timestamp_ms);
    tab.link.seams.arm(Some(trades[149].timestamp_ms));
    let resumed = FeedEvent::Backfilled(trades[149..200].to_vec());
    tab.port.events.push_back(resumed);
    tab.drain_feed(0);
    assert_eq!(tab.flow_pane.series.state.bars().len(), 4);
    assert!(covers_the_force_bar(&tab, drawing));
    assert!(
        tab.paper.is_flat(),
        "no strategy command comes from resumed history"
    );
    assert!(position(&tab).is_none());
    ingest(&mut tab, &trades[200..]);
    assert!(
        !tab.paper.is_flat(),
        "the next ordinary trade runs the queued bar evaluation"
    );
    assert!(
        position(&tab).is_none(),
        "evaluation still follows paper consumption"
    );
    let anchors = tab.anchors_on(PaneSide::Flow);
    let instance = anchors.expect("the pane has held a strategy");
    assert!(matches!(
        instance.for_drawing(drawing).unwrap().armed.state(),
        ArmedState::Fired { .. }
    ));
}

/// A day with a hole recovered after a reconnect cuts the bars the same day
/// cuts without the drop. A resting order whose price traded only in the hole
/// keeps waiting and the lock does not move, until a live print reaches it.
#[test]
fn recovered_prints_cut_the_same_bars_and_leave_orders_and_the_lock_alone() {
    use quantick_paper::trading_lock::{LockHandle, LockRules, TradingLock};

    let mut day = force_bar_tape();
    for at in &mut day[150..200] {
        at.price -= Decimal::TEN;
    }
    let mut whole = tab();
    ingest(&mut whole, &day);

    let mut tab = tab();
    ingest(&mut tab, &day[..150]);
    let lock = LockHandle::new(TradingLock::new(LockRules::default(), None));
    tab.paper.account_mut().set_trading_lock(lock.clone());
    let limit = quantick_trading::EntryKind::Limit;
    assert!(
        tab.paper
            .place_resting(quantick_engine::Side::Buy, limit, 95.0)
    );
    let locked = format!("{lock:?}");

    tab.port
        .events
        .push_back(FeedEvent::Refilled(day[150..200].to_vec()));
    tab.drain_feed(0);
    assert!(position(&tab).is_none(), "no fill from a recovered print");
    assert_eq!(format!("{lock:?}"), locked, "the lock heard nothing");
    ingest(&mut tab, &day[200..]);
    assert_eq!(
        tab.flow_pane.series.state.bars(),
        whole.flow_pane.series.state.bars()
    );

    let mut again = day[200].clone();
    (again.agg_id, again.price) = (202, Decimal::from(94));
    ingest(&mut tab, &[again]);
    assert!(position(&tab).is_some(), "a live print still fills");
}

/// A reconnect refill's prints never go out as live. When they did, a
/// resting order filled at a price nobody could have traded, a strategy
/// fired on a bar that closed while the terminal was away, and the outage
/// read as this feed's latency. A refill is history: bars and the mark.
#[test]
fn a_refill_feeds_the_bars_and_the_mark_never_a_fill_a_strategy_or_the_latency() {
    let trades = force_bar_tape();
    let (mut tab, drawing) = force_bar_tab();
    ingest(&mut tab, &trades[..150]);
    // Settles the anchor as the resume test does, so the hole's bar is in
    // the strategy's region and would fire it if handed over.
    anchor_at_first_print(&mut tab, drawing, trades[0].timestamp_ms);
    let latency = tab.link.latest_trade_latency_ms;
    let report = TapeBackfill {
        from_ms: trades[149].timestamp_ms,
        to_ms: trades[199].timestamp_ms,
        state: BackfillState::Filling,
        received: 50,
    };
    let events = &mut tab.port.events;
    events.push_back(FeedEvent::RefillStatus(report));
    events.push_back(FeedEvent::Refilled(trades[150..200].to_vec()));
    events.push_back(FeedEvent::RefillStatus(TapeBackfill {
        state: BackfillState::Filled,
        ..report
    }));
    tab.drain_feed(0);

    let bars = tab.flow_pane.series.state.bars().len();
    assert_eq!(bars, 4, "the hole builds bars");
    assert_eq!((tab.link.live_trades, tab.core.history_trades), (150, 50));
    let mark = tab.paper.account().mark_price();
    assert_eq!(mark, Some(trades[199].price), "the mark moves");
    assert!(tab.paper.is_flat(), "no strategy command from the hole");
    assert!(position(&tab).is_none(), "nothing fills against the hole");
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
    ingest(&mut tab, &trades[200..]);
    assert!(
        tab.paper.is_flat(),
        "a bar closed inside the hole never reaches the strategy"
    );
    assert!(position(&tab).is_none());
}

/// Two instances co-triggered by one closed bar must not stack: the
/// first one's *queued* entry already occupies the account, so the
/// second holds fire — "at most one live operation per chart" is a
/// property of the gate, not of luck.
#[test]
fn co_triggered_instances_do_not_stack_orders() {
    let mut tab = tab();
    let mut form = StoredPreset::starting_point(quantick_engine::Side::Buy);
    form.window = 3;
    form.min_range = "0".to_owned();
    armed_region(&mut tab, PaneSide::Flow, 100.0, 110.0, &form);
    armed_region(&mut tab, PaneSide::Flow, 95.0, 115.0, &form);

    let mut id = 0u64;
    bar(&mut tab, &mut id, "100", "101");
    bar(&mut tab, &mut id, "101", "102");
    bar(&mut tab, &mut id, "102", "103");
    bar(&mut tab, &mut id, "103", "107");
    let fired = tab
        .anchors_on(PaneSide::Flow)
        .expect("the pane has held a strategy")
        .instances
        .iter()
        .filter(|instance| matches!(instance.armed.state(), ArmedState::Fired { .. }))
        .count();
    assert_eq!(
        fired, 1,
        "the queued entry blocks the second instance: the simulator models one netted position carrying one bracket, so a second fill would overwrite the first's stop with no event"
    );
}
