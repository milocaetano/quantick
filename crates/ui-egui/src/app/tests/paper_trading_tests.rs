use crate::panel_test_support::TestPass as _;
mod pane_model_tests;
mod tape_aim_tests;

use super::*;

/// One live buy print at `price` on the active tab, numbered by `id`.
pub(super) fn print(app: &mut QuantickApp, id: &mut u64, price: &str) {
    *id += 1;
    let trade = quantick_engine::Trade {
        agg_id: *id,
        timestamp_ms: 1_700_000_000_000 + *id as i64 * 100,
        price: rust_decimal::Decimal::from_str_exact(price).unwrap(),
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    app.active_tab_mut()
        .ingest_live_trade_at(&trade, trade.timestamp_ms);
}

/// One Tick(50) bar: 49 prints at `open`, the fiftieth at `close`.
pub(super) fn bar(app: &mut QuantickApp, id: &mut u64, open: &str, close: &str) {
    for _ in 0..49 {
        print(app, id, open);
    }
    print(app, id, close);
}

/// A rectangle from `lo` to `hi` on `side`'s pane, across bars 0 to 30.
fn region(app: &mut QuantickApp, side: pane::PaneSide, lo: f64, hi: f64) -> drawings::DrawingId {
    let rectangle = drawing_tool(drawings::RECTANGLE_TOOL_ID);
    let set = &mut app.active_tab_mut().pane_mut(side).drawings;
    set.place(rectangle, drawings::ChartPoint::at(0.0, lo));
    set.place(rectangle, drawings::ChartPoint::at(30.0, hi));
    set.items().last().expect("the rectangle was placed").id
}

/// Arms `form` on `drawing` through the same call the dialog makes.
fn arm(
    app: &mut QuantickApp,
    side: pane::PaneSide,
    drawing: drawings::DrawingId,
    form: &quantick_strategy::presets::StoredPreset,
) {
    app.runtime
        .tabs
        .runtime_mut(app.runtime.tabs.active_index())
        .arm_strategy_instance(
            &mut *app.audio.alerts,
            side,
            drawing,
            form,
            "test".to_owned(),
        )
        .expect("the form compiles and the drawing exists");
}

/// A rectangle from `lo` to `hi` on `side`'s pane with `form` armed on it.
fn armed_region(
    app: &mut QuantickApp,
    side: pane::PaneSide,
    lo: f64,
    hi: f64,
    form: &quantick_strategy::presets::StoredPreset,
) -> drawings::DrawingId {
    let drawing = region(app, side, lo, hi);
    arm(app, side, drawing, form);
    drawing
}

/// A print the market made while nobody was listening is history, not a
/// live arrival. Run through the live path it would fill a resting order
/// at a price the trader could never have been filled at, and report the
/// length of the outage as this feed's delay.
#[test]
fn a_recovered_print_seeds_the_mark_and_fills_nothing() {
    let (mut app, _notices, (events, _book)) = test_app_with_notices();
    events
        .blocking_send(FeedEvent::LiveBatch(vec![trade(1)]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    let floor = app
        .active_tab()
        .link
        .latest_trade_ms
        .expect("a print landed");
    let live_before = app.active_tab().link.live_trades;
    let lag_before = app.active_tab().link.latest_trade_latency_ms;

    app.active_tab_mut().link.seams.arm(Some(floor));
    let recovered = quantick_engine::Trade {
        agg_id: 2,
        timestamp_ms: floor + 4 * 60_000,
        ..trade(2)
    };
    events
        .blocking_send(FeedEvent::LiveBatch(vec![trade(1), recovered.clone()]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);

    let tab = app.active_tab();
    assert_eq!(
        tab.link.live_trades, live_before,
        "a recovered print is history; it is not a live arrival"
    );
    assert_eq!(
        tab.link.latest_trade_latency_ms, lag_before,
        "the age of the outage is not this feed's delay"
    );
    assert_eq!(
        tab.link.latest_trade_ms,
        Some(recovered.timestamp_ms),
        "the chart still moved forward to it"
    );
}

/// Paper trading through the app's own event path: backfill only seeds
/// (never fills), the toolbar buy queues, the next live print fills, and
/// the status-bar cell reports the simulated position.
#[test]
fn a_simulated_buy_fills_from_the_next_live_print_only() {
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![trade(2)]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    assert!(app.active_tab().paper.ready(), "backfill seeds the mark");
    assert!(
        app.active_tab().paper.status_cell().is_none(),
        "an untouched simulator owes no status line"
    );

    app.apply_toolbar_action(ToolbarAction::PaperBuy);
    assert!(
        app.active_tab().paper.status_cell().is_some(),
        "a queued market order is visible state"
    );
    evt_tx.try_send(FeedEvent::Live(trade(4))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    let (text, _) = app
        .active_tab()
        .paper
        .status_cell()
        .expect("the fill opened a position");
    assert!(
        text.starts_with("SIM"),
        "the cell is labeled simulated: {text}"
    );
    assert!(
        app.status_model().sim_pnl.is_some(),
        "the status bar model carries the cell"
    );
}

/// The toolbar's exit control end to end: with a position open the model
/// grows the ✕ button, the close action queues, the next print fills it,
/// and the status cell switches from naming the position to `flat`.
#[test]
fn the_toolbar_close_action_exits_the_open_position() {
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    // The close journals; without this the test writes a real
    // `paper-trades/` folder into the crate's source tree.
    let dir = crate::scratch::ScratchDir::new("paper-app-close");
    app.active_tab_mut()
        .paper
        .redirect_history_dir(dir.path().to_path_buf());
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![trade(2)]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    app.apply_toolbar_action(ToolbarAction::PaperBuy);
    evt_tx.try_send(FeedEvent::Live(trade(4))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    let (text, _) = app.active_tab().paper.status_cell().expect("open");
    assert!(text.contains("LONG"), "the cell names the side: {text}");
    assert!(
        app.active_tab().paper.close_button_label().is_some(),
        "an open position grows the toolbar exit"
    );

    app.apply_toolbar_action(ToolbarAction::PaperClose);
    evt_tx.try_send(FeedEvent::Live(trade(6))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    assert!(
        app.active_tab().paper.position_summary().is_none(),
        "the close filled at the next print"
    );
    let (text, _) = app.active_tab().paper.status_cell().expect("history");
    assert!(text.contains("flat"), "the cell says flat: {text}");
    assert!(
        app.active_tab().paper.close_button_label().is_none(),
        "flat removes the toolbar exit"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The toolbar's reverse beside the close: one press turns a long into a
/// short of the same size at the next print.
#[test]
fn the_toolbar_reverse_action_flips_the_open_position() {
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    let dir = crate::scratch::ScratchDir::new("paper-app-reverse");
    app.active_tab_mut()
        .paper
        .redirect_history_dir(dir.path().to_path_buf());
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![trade(2)]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    app.apply_toolbar_action(ToolbarAction::PaperBuy);
    evt_tx.try_send(FeedEvent::Live(trade(4))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    let (text, _) = app.active_tab().paper.status_cell().expect("open");
    assert!(text.contains("LONG"), "the cell names the side: {text}");

    app.apply_toolbar_action(ToolbarAction::PaperReverse);
    evt_tx.try_send(FeedEvent::Live(trade(6))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    let (text, _) = app.active_tab().paper.status_cell().expect("open");
    assert!(text.contains("SHORT"), "the reverse filled short: {text}");
    assert_eq!(
        app.active_tab().paper.close_button_label().as_deref(),
        Some("Close 1 SHORT"),
        "the same size, the other way"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A source reset (replay seek, feed switch) flattens the simulated
/// position at the last mark and journals the round trip — the same
/// honesty contract the drawings' clear follows.
#[test]
fn a_source_reset_flattens_the_simulated_position_and_journals_it() {
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    let dir = crate::scratch::ScratchDir::new("paper-app-reset");
    app.active_tab_mut()
        .paper
        .redirect_history_dir(dir.path().to_path_buf());
    // No `set_symbol` here: the tab's own drain syncs the journal to its
    // symbol before reading a single event, which is what makes the
    // folder assertion below a proof of that wiring too.
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![trade(2)]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    app.apply_toolbar_action(ToolbarAction::PaperBuy);
    evt_tx.try_send(FeedEvent::Live(trade(4))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);

    evt_tx.try_send(FeedEvent::Reset).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    assert!(
        app.active_tab().paper.status_cell().is_some(),
        "the realized history keeps the cell alive"
    );
    let files: Vec<_> = std::fs::read_dir(dir.join("TESTUSDT"))
        .expect("the flatten was journaled under the symbol's folder")
        .flatten()
        .collect();
    assert_eq!(files.len(), 1, "one session, one history file");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn one_ui_drain_uses_one_observation_for_single_and_batched_trades() {
    use std::cell::Cell;

    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    let last_trade = trade(3);
    let received_at_ms = last_trade.timestamp_ms + 75;
    evt_tx.try_send(FeedEvent::Live(trade(1))).unwrap();
    evt_tx
        .try_send(FeedEvent::LiveBatch(vec![trade(2), last_trade]))
        .unwrap();
    let clock_calls = Cell::new(0_u32);

    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || {
        clock_calls.set(clock_calls.get() + 1);
        received_at_ms
    });

    assert_eq!(clock_calls.get(), 1, "one wall-clock read per UI drain");
    // Per market. The window's own summary counter adds these up across
    // every tab, in `drain_tabs`.
    assert_eq!(app.active_tab().link.live_trades, 3);
    assert_eq!(app.active_tab().link.trade_arrival_ms(), Some(75));
    assert_eq!(
        app.active_tab().flow_pane.series.state.timeline_revision(),
        3
    );
    assert_eq!(
        app.active_tab()
            .flow_pane
            .series
            .state
            .partial()
            .map(|bar| bar.trade_count),
        Some(3)
    );
}

/// A band nothing can fill never takes width from the candles.
///
/// The strip draws resting depth and the aggressions landing into it. A
/// source with neither fills none of it, and the shipped default is what
/// made that reachable — the layer opened off until now, so the missing
/// capability gate never showed. Permanently narrowing the candles for a
/// blank rect is the one way this branch could make a chart worse.
#[test]
fn a_source_that_fills_neither_half_gets_no_live_strip() {
    let (app, _commands) = app_without_depth();
    let pane = &app.active_tab().flow_pane;
    assert!(
        pane.layers.requested(ChartLayer::LiveStrip),
        "the shipped config switched it on, which is what makes the gate matter"
    );
    assert_eq!(
        pane.live_strip_width(crate::config::FeedCapabilities::none()),
        0.0,
        "no book and no traded volume: the band would draw nothing"
    );
    assert!(
        pane.layer_blocked(
            ChartLayer::LiveStrip,
            crate::config::FeedCapabilities::none()
        )
        .is_some(),
        "and the menu says why instead of offering a switch that does nothing"
    );
}

/// The whole semi-automatic loop in one place: a rectangle drawn on the
/// chart, a force-bar strategy armed on it through the same call the
/// dialog makes, and the tape walking the operation from trigger to
/// take profit. The human drew the fence; the machine pulled the
/// trigger; the simulator answered with fills the tape proves.
#[test]
fn an_armed_rectangle_fires_on_the_force_bar_inside_it() {
    let (mut app, _events, _commands, _book) = test_app();
    let mut form =
        quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Buy);
    form.window = 3;
    // The fixture's bodies are 4 points; the elephant floor is off so
    // the test exercises the band, not the floor (which has its own).
    form.min_range = "0".to_owned();
    let drawing = armed_region(&mut app, pane::PaneSide::Flow, 100.0, 110.0, &form);

    let mut id = 0u64;
    // Three body-1 warmup bars inside the region: quiet, nothing fires.
    bar(&mut app, &mut id, "100", "101");
    bar(&mut app, &mut id, "101", "102");
    bar(&mut app, &mut id, "102", "103");
    assert!(
        app.active_tab().paper.is_flat(),
        "warmup bars must not fire"
    );

    // The force bar: body 4 against an average of (1+1+4)/3 = 2, closing
    // at 107 inside the region. The command queues on the close — the
    // account is no longer clean (the queued entry counts, which is
    // exactly what stops a second instance stacking on the same bar) —
    // but nothing has filled yet.
    bar(&mut app, &mut id, "103", "107");
    assert!(
        !app.active_tab().paper.is_flat(),
        "the queued entry occupies the account before it fills"
    );
    assert!(
        matches!(
            app.active_tab()
                .anchors_on(crate::pane::PaneSide::Flow)
                .for_drawing(drawing)
                .expect("instance")
                .armed
                .state(),
            quantick_strategy::ArmedState::Fired { .. }
        ),
        "a market order fills on the *next* print, exactly like a hand"
    );
    // …and the next print fills it.
    print(&mut app, &mut id, "107.5");
    assert_eq!(
        app.active_tab()
            .anchors_on(crate::pane::PaneSide::Flow)
            .for_drawing(drawing)
            .expect("instance")
            .armed
            .state(),
        &quantick_strategy::ArmedState::InPosition,
        "the entry met the tape at the print after the trigger"
    );

    // Take profit = close 107 + 1× range 4 = 111: a print at the level
    // closes the operation.
    print(&mut app, &mut id, "111");
    assert!(
        app.active_tab().paper.is_flat(),
        "the projected take profit closed the operation"
    );

    // The completion bar: the one-shot instance walks to done and holds
    // fire forever after.
    for _ in 0..48 {
        print(&mut app, &mut id, "108");
    }
    let instance = (app.active_tab().anchors_on(crate::pane::PaneSide::Flow))
        .for_drawing(drawing)
        .expect("the instance still rides the drawing");
    assert_eq!(
        instance.armed.state(),
        &quantick_strategy::ArmedState::Done,
        "one shot per arming: after the round trip the instance is done"
    );
}

/// One print, one bar, one sound: the whole alarm chain from the tape to
/// the platform's sink, with a recorder standing in for the speaker.
///
/// The two halves the trader asked for are both here. The **preview**
/// fires part-way through a bar that has not closed — before any order
/// could exist, which is the head start the alarm is for — and the
/// **alarm-only** instance places nothing while it does, because this
/// trader is executing on another platform.
#[test]
fn the_signal_alarm_sounds_mid_bar_and_places_nothing() {
    let (mut app, _events, _commands, _book) = test_app();
    let recorder = crate::audio::RecordingAlerts::default();
    app.audio.alerts = Box::new(recorder.clone());

    let mut form =
        quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Buy);
    form.window = 3;
    form.min_range = "0".to_owned();
    form.alarm = true;
    form.alarm_when = "share".to_owned();
    form.alarm_share_percent = 70;
    // One sound per bar keeps the assertion about *which* bar spoke
    // rather than about the wall clock a cooldown would consult.
    form.alarm_repeat = "once_per_bar".to_owned();
    // A library clip with a cut, so the recorder can show the length
    // travelled with the sound all the way from the form to the sink
    // (a platform beep would arrive whole, cut or no cut).
    let clip = crate::audio::AlertSound::in_category(crate::audio::SoundCategory::Standard)
        .next()
        .expect("a standard clip is shipped");
    form.alarm_sound = clip.token().to_owned();
    form.alarm_play_secs = Some(3);
    form.alarm_only = true;
    let drawing = armed_region(&mut app, pane::PaneSide::Flow, 100.0, 110.0, &form);
    assert_eq!(
        recorder.warmed_up(),
        vec![crate::audio::Cue::cut_after(clip, 3)],
        "arming warms the sink up for the cue it will be asked for"
    );

    let mut id = 0u64;
    // Three body-1 warmup bars inside the region: quiet, and silent.
    bar(&mut app, &mut id, "100", "101");
    bar(&mut app, &mut id, "101", "102");
    bar(&mut app, &mut id, "102", "103");
    app.audio.play_pending(
        app.runtime
            .tabs
            .iter_mut()
            .flat_map(|tab| tab.core.market.drain_alarms()),
    );
    assert!(
        recorder.sounds().is_empty(),
        "a warming ruler has nothing to announce: {:?}",
        recorder.sounds()
    );

    // The signal bar, in two halves. Its first print sets the open at
    // 103; the rest move the close to 107, a body of 4 against an
    // average of 2 — force, from print two onward. A Tick(50) bar's
    // 70% gate opens on print 35, so prints 2 to 34 are the control:
    // the bar already qualifies and the alarm is still holding.
    print(&mut app, &mut id, "103");
    for _ in 0..33 {
        print(&mut app, &mut id, "107");
    }
    app.audio.play_pending(
        app.runtime
            .tabs
            .iter_mut()
            .flat_map(|tab| tab.core.market.drain_alarms()),
    );
    assert!(
        recorder.sounds().is_empty(),
        "before 70% of the bar the alarm holds its tongue: {:?}",
        recorder.sounds()
    );

    // Print 35 crosses the share. The bar has not closed.
    print(&mut app, &mut id, "107");
    app.audio.play_pending(
        app.runtime
            .tabs
            .iter_mut()
            .flat_map(|tab| tab.core.market.drain_alarms()),
    );
    assert_eq!(
        recorder.cues(),
        vec![crate::audio::Cue::cut_after(clip, 3)],
        "past the share the forming bar alarms, in the preset's own sound, cut \
             where the preset said"
    );
    let instance = app
        .active_tab()
        .anchors_on(crate::pane::PaneSide::Flow)
        .for_drawing(drawing)
        .expect("instance");
    assert_eq!(
        instance.mark,
        crate::strategy_anchors::AlarmMark::Preview,
        "a bar that has not closed is announced as provisional"
    );
    assert!(
        app.active_tab().paper.is_flat(),
        "the alarm sounded and nothing was ordered — the bar is still open"
    );

    // The rest of the bar, then its close. Once per bar means the
    // trader hears this signal exactly once, however many prints agree.
    for _ in 0..15 {
        print(&mut app, &mut id, "107");
    }
    app.audio.play_pending(
        app.runtime
            .tabs
            .iter_mut()
            .flat_map(|tab| tab.core.market.drain_alarms()),
    );
    assert_eq!(
        recorder.sounds(),
        vec![clip],
        "one sound per bar, whatever the tape does inside it"
    );
    let instance = app
        .active_tab()
        .anchors_on(crate::pane::PaneSide::Flow)
        .for_drawing(drawing)
        .expect("instance");
    assert_eq!(
        instance.mark,
        crate::strategy_anchors::AlarmMark::Confirmed,
        "the bar closed still qualifying: the preview held"
    );
    assert_eq!(
        instance.armed.state(),
        &quantick_strategy::ArmedState::Armed,
        "an alarm-only instance is never spent — it keeps watching"
    );
    assert!(
        app.active_tab().paper.is_flat(),
        "alarm only: the whole bar passed and no order was ever placed"
    );
}

/// Two instances co-triggered by one closed bar must not stack: the
/// first one's *queued* entry already occupies the account, so the
/// second holds fire — "at most one live operation per chart" is a
/// property of the gate, not of luck.
#[test]
fn co_triggered_instances_do_not_stack_orders() {
    let (mut app, _events, _commands, _book) = test_app();
    let mut form =
        quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Buy);
    form.window = 3;
    form.min_range = "0".to_owned();
    armed_region(&mut app, pane::PaneSide::Flow, 100.0, 110.0, &form);
    armed_region(&mut app, pane::PaneSide::Flow, 95.0, 115.0, &form);

    let mut id = 0u64;
    bar(&mut app, &mut id, "100", "101");
    bar(&mut app, &mut id, "101", "102");
    bar(&mut app, &mut id, "102", "103");
    // One force bar inside both regions: both triggers say fire, the
    // gate lets exactly one through.
    bar(&mut app, &mut id, "103", "107");
    let fired = app
        .active_tab()
        .anchors_on(crate::pane::PaneSide::Flow)
        .instances
        .iter()
        .filter(|instance| {
            matches!(
                instance.armed.state(),
                quantick_strategy::ArmedState::Fired { .. }
            )
        })
        .count();
    assert_eq!(
        fired, 1,
        "the queued entry blocks the second instance: the simulator models one netted position carrying one bracket, so a second fill would overwrite the first's stop with no event"
    );
}

/// The safety sweeps are wired, not just written: a rebuilt timeline
/// disarms every instance with the reset's own reason on the badge.
#[test]
fn a_timeline_reset_disarms_the_armed_instances_by_name() {
    let (mut app, _events, _commands, _book) = test_app();
    let form =
        quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Sell);
    let drawing = armed_region(&mut app, pane::PaneSide::Flow, 100.0, 110.0, &form);

    app.active_tab_mut().reset_market_state(true);

    let instance = (app.active_tab().anchors_on(crate::pane::PaneSide::Flow))
        .for_drawing(drawing)
        .expect("still attached");
    assert_eq!(
        instance.armed.state(),
        &quantick_strategy::ArmedState::Disarmed {
            reason: quantick_strategy::DisarmReason::TimelineReset
        },
        "a judgement armed on the old timeline must not carry into the new one"
    );
}

/// Through the real frame pipeline — real pointer events, the pane's own
/// scale — a click on the ✕ of a working order's chart tag cancels the
/// order. It must never read as a drag on the order's line: the hit-test
/// is geometric at press time, because a cached pixel rect goes stale
/// the moment a live chart autoscales between paint and press.
#[test]
fn clicking_the_chart_tag_close_cancels_the_order() {
    let ctx = egui::Context::default();
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![
            trade(2),
            trade(6),
            trade(10),
            trade(14),
            trade(18),
        ]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    // A resting buy limit in the middle of the backfilled price range,
    // so its line and tag are on screen.
    let price = Decimal::new(1005, 1);
    app.active_tab_mut()
        .paper
        .apply_sim_command_for_tests(quantick_trading::Command::PlaceLimit {
            side: quantick_engine::Side::Buy,
            quantity: Decimal::ONE,
            price,
            bracket: quantick_trading::Bracket::none(),
            cancel_at: None,
            flat_only: false,
        });
    assert_eq!(app.active_tab().paper.working_orders().len(), 1);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);

    let chart = app
        .active_tab()
        .flow_pane
        .frame
        .chart_area
        .expect("the pane laid out");
    let tag_right = app
        .active_tab()
        .flow_pane
        .frame
        .candles_right
        .unwrap_or(chart.right());
    let y = price_y(&app, PaneSide::Flow, 100.5);
    let close = quantick_paper::desk::geometry::close_button_rect(
        tag_right,
        quantick_paper::desk::geometry::clamp_tag_center(y, chart.top(), chart.bottom()),
    )
    .center();
    let close = egui::pos2(close.x, close.y);
    drag_chart(&mut app, &ctx, close, close);
    assert!(
        app.active_tab().paper.working_orders().is_empty(),
        "the click cancelled the order instead of dragging it"
    );
}

/// The same ✕, with a drawing tool armed: the button is the tool's, and
/// it can only be handed out once.
///
/// The armed tool used to return early from the whole navigation pass,
/// which is what kept the paper layer from also seeing the press. Fixing
/// that (audit S2) without gating the paper gesture would mean one click
/// dropping an anchor *and* cancelling a working order.
#[test]
fn an_armed_tool_does_not_also_cancel_the_order_under_the_pointer() {
    let ctx = egui::Context::default();
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![
            trade(2),
            trade(6),
            trade(10),
            trade(14),
            trade(18),
        ]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    let price = Decimal::new(1005, 1);
    app.active_tab_mut()
        .paper
        .apply_sim_command_for_tests(quantick_trading::Command::PlaceLimit {
            side: quantick_engine::Side::Buy,
            quantity: Decimal::ONE,
            price,
            bracket: quantick_trading::Bracket::none(),
            cancel_at: None,
            flat_only: false,
        });
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));

    let chart = app
        .active_tab()
        .flow_pane
        .frame
        .chart_area
        .expect("the pane laid out");
    let tag_right = app
        .active_tab()
        .flow_pane
        .frame
        .candles_right
        .unwrap_or(chart.right());
    let y = price_y(&app, PaneSide::Flow, 100.5);
    let close = quantick_paper::desk::geometry::close_button_rect(
        tag_right,
        quantick_paper::desk::geometry::clamp_tag_center(y, chart.top(), chart.bottom()),
    )
    .center();
    let close = egui::pos2(close.x, close.y);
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
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![
            trade(2),
            trade(6),
            trade(10),
            trade(14),
            trade(18),
        ]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    let price = Decimal::new(1005, 1);
    app.active_tab_mut()
        .paper
        .apply_sim_command_for_tests(quantick_trading::Command::PlaceLimit {
            side: quantick_engine::Side::Buy,
            quantity: Decimal::ONE,
            price,
            bracket: quantick_trading::Bracket::none(),
            cancel_at: None,
            flat_only: false,
        });
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);

    let chart = app
        .active_tab()
        .flow_pane
        .frame
        .chart_area
        .expect("the pane laid out");
    let tag_right = app
        .active_tab()
        .flow_pane
        .frame
        .candles_right
        .unwrap_or(chart.right());
    let y = price_y(&app, PaneSide::Flow, 100.5);
    let close = quantick_paper::desk::geometry::close_button_rect(
        tag_right,
        quantick_paper::desk::geometry::clamp_tag_center(y, chart.top(), chart.bottom()),
    )
    .center();
    let close = egui::pos2(close.x, close.y);
    let secondary = |pressed| egui::Event::PointerButton {
        pos: close,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![egui::Event::PointerMoved(close), secondary(true)],
    );
    for pressed in [true, false] {
        run_frame_with_events(&mut app, &ctx, vec![pointer_button(close, pressed)]);
    }
    assert!(
        app.active_tab().paper.working_orders().is_empty(),
        "the close cancels while the right button is still down"
    );
    run_frame_with_events(&mut app, &ctx, vec![secondary(false)]);
}

/// Copying the band copies the bot. A trader who duplicates a region
/// wants it watched the same way; re-typing the form on every copy is a
/// step that only existed because the copy forgot.
///
/// State does not travel with it. The copy starts armed and idle: a
/// cloned `Fired` would hang a second badge on one order, and a cloned
/// spent one-shot would arrive already finished.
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
    // Drawn over history, so it needs the band that runs to the chart's
    // edge before anything can be armed on it — the same refusal a
    // trader meets, and the way they answer it.
    {
        let pane = &mut app.active_tab_mut().flow_pane;
        let index = pane.drawings.index_of(source).expect("drawing lives");
        pane.drawings.items_mut()[index]
            .payload
            .as_any_mut()
            .downcast_mut::<drawings::RectanglePayload>()
            .expect("a rectangle carries a rectangle payload")
            .extend_right = true;
    }

    let mut form =
        quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Sell);
    form.window = 7;
    form.min_range = "0".to_owned();
    form.alarm = true;
    app.runtime
        .tabs
        .runtime_mut(app.runtime.tabs.active_index())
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

    run_frame_with_modifiers(
        &mut app,
        &ctx,
        vec![key_press_with(egui::Key::D, egui::Modifiers::COMMAND)],
        egui::Modifiers::COMMAND,
    );

    let pane = &app.active_tab().flow_pane;
    assert_eq!(pane.drawings.items().len(), 2, "the band was duplicated");
    let copy = pane.drawings.items()[1].id;
    assert_ne!(copy, source);
    let anchors = app.active_tab().anchors_on(crate::pane::PaneSide::Flow);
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

/// The paper panel used to keep a toast of its own: same lane along the
/// chart's bottom edge, 96px up instead of 44, on a 4-second clock
/// against the surface's 8. Two acknowledgements could therefore sit on
/// top of each other and disagree about how long one lasts. There is one
/// lane now, and a simulator message travels down it.
#[test]
fn a_paper_acknowledgement_reaches_the_windows_one_toast() {
    let (mut app, _commands) = app_with_history(50);
    assert!(app.surfaces.toast.model_state.message().is_none());

    app.runtime
        .tabs
        .runtime_mut(0)
        .paper
        .show_toast("SIM: dropped at the fill - no bid".to_owned());
    frame_tail::settle_paper_panels(
        &mut app.runtime.tabs,
        &mut app.surfaces.toast,
        Instant::now(),
    );

    assert_eq!(
        app.surfaces.toast.model_state.message(),
        Some("SIM: dropped at the fill - no bid"),
        "the panel posts, the window's one toast shows it"
    );
    assert!(
        !app.surfaces.toast.model_state.offers_undo(),
        "a fill cannot be taken back, so no button pretends it can"
    );
}

/// And the panel keeps nothing back: draining takes the message, so one
/// acknowledgement is shown once however many frames pass before the
/// next.
#[test]
fn a_paper_acknowledgement_is_handed_over_once() {
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .tabs
        .runtime_mut(0)
        .paper
        .show_toast("SIM: flat".to_owned());
    frame_tail::settle_paper_panels(
        &mut app.runtime.tabs,
        &mut app.surfaces.toast,
        Instant::now(),
    );
    app.surfaces.toast.model_state = Default::default();
    frame_tail::settle_paper_panels(
        &mut app.runtime.tabs,
        &mut app.surfaces.toast,
        Instant::now(),
    );
    assert!(
        app.surfaces.toast.model_state.message().is_none(),
        "the outbox was emptied by the first drain"
    );
}

/// A reset that could not be written leaves the entry live.
///
/// The old arrangement is still on disk and will still be restored, so
/// telling the trader "nothing saved yet" — and disabling the only control
/// that would let them try again — states the opposite of what is true.
#[test]
fn a_reset_that_failed_leaves_the_entry_live() {
    let (mut app, _commands) = app_with_history(50);
    // A path inside a directory that does not exist: the write fails,
    // which is the case a read-only home or a full disk produces.
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("reset-fails").join("nope.toml"));
    app.surfaces.toolrail.set_favorites(&["measure".to_owned()]);
    app.runtime.workspace.files.session_mut().set_saved(true);

    app.commit_desk(DeskWrite::Forget);

    assert!(
        app.runtime.workspace.files.session().saved(),
        "a reset that did not happen must stay retryable"
    );
}

/// Slot ids are per pane, so the same number means different indicators
/// on the two of them. A removal is mirrored by *layout position*, never
/// by number: with two indicators on every pane, removing the second on
/// the time pane removes the second on the flow pane — whatever numbers
/// either pane gave them.
#[test]
fn removing_a_slot_on_one_pane_removes_its_layout_position_everywhere() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = split_app(&ctx, 200);

    let point = pane_point(&app, PaneSide::Flow);
    click_chart(&mut app, &ctx, point);
    app.apply_toolbar_action(ToolbarAction::AddNative("native.ema"));
    app.apply_toolbar_action(ToolbarAction::AddNative("native.cvd"));
    settle_indicators(&mut app);
    assert_eq!(
        app.runtime.indicators.registry.slot_kinds().len(),
        4,
        "two indicators, mirrored onto two panes"
    );

    let point = pane_point(&app, PaneSide::Time(0));
    click_chart(&mut app, &ctx, point);
    let time_cvd = app
        .active_tab()
        .time_pane()
        .expect("time pane")
        .indicators
        .all()[1]
        .slot;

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

/// A position carried into a replay switch belongs to the session
/// that is ending: its forced flatten must journal under that
/// session's source, not the one the switch is about to install.
#[test]
fn a_replay_switch_flattens_under_the_session_that_owned_the_position() {
    let ctx = egui::Context::default();
    let (mut app, _events, _commands) = history_app(&ctx);
    let dir = crate::scratch::ScratchDir::new("switch-source-test");
    let print = |agg_id: u64, price: i64| quantick_engine::Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small ids") * 1000,
        price: rust_decimal::Decimal::from(price),
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    {
        let paper = &mut app.active_tab_mut().paper;
        paper.redirect_history_dir(dir.path().to_path_buf());
        paper.set_symbol("SWITCHSRC");
        paper.seed(&print(0, 100));
        paper.market(quantick_engine::Side::Buy);
        paper.on_trade(&print(1, 100));
        assert!(
            paper.position_summary().is_some(),
            "a live position is open going into the switch"
        );
    }
    let text = "# quantick,csv,1\n# symbol=WINJ26\n# timezone=-03:00\n\
                    Date,Time,Price,Volume,Side\n\
                    2026-03-16,10:01:08.000,182035,12,B\n";
    let session = quantick_replay::Session::from_text(
        std::path::Path::new("WINJ26_2026-03-16.csv"),
        text,
        quantick_replay::ParseOptions::default(),
    )
    .expect("fixture session parses");
    with_config(&mut app, |tab, config| {
        tab.open_replay(
            config,
            quantick_feed::ReplayRequest {
                session: std::sync::Arc::new(session),
                options: quantick_feed::ReplayOptions {
                    autoplay: false,
                    ..Default::default()
                },
            },
        )
    });
    let folder = dir.join("SWITCHSRC");
    let files: Vec<_> = std::fs::read_dir(&folder)
        .expect("the forced flatten journaled")
        .flatten()
        .collect();
    assert_eq!(files.len(), 1, "one session file for the flattened trade");
    let parsed =
        quantick_sim::history::parse(&std::fs::read_to_string(files[0].path()).expect("readable"))
            .expect("valid history");
    assert_eq!(
        parsed.source,
        Some(quantick_sim::history::SessionSource::Live),
        "the live session's trade files as live, not under the replay"
    );
    assert_eq!(parsed.trades.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A chart cut by trades carries no venue candle until the trader asks —
/// and then carries the venue's own minutes, unfolded.
///
/// The default half is the important one: a tick chart has always opened
/// on the prints this session saw, and a candle appearing in front of them
/// unasked would be this change taking a decision that is the trader's.
#[test]
fn a_chart_cut_by_trades_takes_the_venue_lead_in_only_when_asked() {
    let ctx = egui::Context::default();
    let (mut app, events, _commands) = history_app(&ctx);
    events
        .try_send(FeedEvent::OhlcvHistory {
            interval_ms: quantick_feed::OHLCV_BASE_INTERVAL_MS,
            bars: venue_history(120),
            slice: quantick_feed::OhlcvSlice::Last { complete: true },
        })
        .unwrap();
    app.drain_tabs();

    let tab = app.active_tab();
    assert_eq!(
        tab.pane(PaneSide::Time(0)).seam_slot(),
        120,
        "the time pane wears the prefix, as it always has"
    );
    assert_eq!(
        tab.flow_pane.seam_slot(),
        0,
        "and the tick chart beside it is untouched by default"
    );

    app.runtime.history.venue_lead_in = true;
    app.drain_tabs();
    assert_eq!(
        app.active_tab().flow_pane.seam_slot(),
        120,
        "switched on, the tick chart carries the venue's own minutes"
    );
    assert_eq!(
        app.active_tab().pane(PaneSide::Time(0)).seam_slot(),
        120,
        "and the time pane is unaffected by a switch that is not about it"
    );

    app.runtime.history.venue_lead_in = false;
    app.drain_tabs();
    assert_eq!(
        app.active_tab().flow_pane.seam_slot(),
        0,
        "and switching it back off takes them away again"
    );
}

/// Closing a tab ends that market's paper-trading session, and the
/// simulator's honesty contract says a session ends in a labeled,
/// journaled flatten — never by vanishing with its window. Everything
/// else a tab owns can simply be dropped; an open position is state the
/// user created, so it is the one thing `Tab::close` has to settle.
#[test]
fn closing_a_tab_flattens_and_journals_its_simulated_position() {
    let ctx = egui::Context::default();
    let (mut app, _cmd_rx) = app_with_history(50);
    let ends = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let dir = crate::scratch::ScratchDir::new("paper-tab-close");
    app.active_tab_mut()
        .paper
        .redirect_history_dir(dir.path().to_path_buf());

    // A filled position on the second tab: backfill seeds the mark, the
    // toolbar queues the order, the next live print fills it.
    ends.events
        .try_send(FeedEvent::Backfilled(vec![trade(2)]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    app.apply_toolbar_action(ToolbarAction::PaperBuy);
    ends.events.try_send(FeedEvent::Live(trade(4))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
    assert!(
        app.active_tab().paper.status_cell().is_some(),
        "this proof needs an open simulated position to lose"
    );

    app.apply_tab_action(TabAction::Close(1));

    assert_eq!(app.runtime.tabs.len(), 1, "the tab is gone");
    let files: Vec<_> = std::fs::read_dir(dir.join("ETHUSDT"))
        .expect("the flatten was journaled under the closed tab's symbol")
        .flatten()
        .collect();
    assert_eq!(files.len(), 1, "one session, one history file");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A trade action reaches the active tab's desk and the window's journal:
/// the order rests in that tab's account, and the record names the hand
/// that asked. What the handler answers - brackets, refusals, cancels and
/// the journal's payload - is `quantick-control-handlers`' to test.
#[test]
fn a_trade_action_reaches_the_active_desk_and_the_journal() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(40);
    run_frame(&mut app, &ctx);
    let mark = app
        .active_tab()
        .paper
        .mark_price()
        .expect("the history seeded a price");

    let placed = app
        .control_action(
            quantick_control_handlers::trade::PLACE_CAPABILITY_ID,
            quantick_control_handlers::trade::CAPABILITY_VERSION,
            crate::control::ActionOrigin::Human,
            serde_json::json!({
                "side": "buy",
                "kind": "limit",
                "quantity": "1",
                "price": (mark - rust_decimal::Decimal::ONE).to_string(),
            }),
        )
        .expect("the action dispatches");
    assert_eq!(placed["accepted"], true, "{placed}");
    assert_eq!(
        app.active_tab().paper.working_orders().len(),
        1,
        "the order rests in the active tab's account"
    );

    let events = app
        .control
        .control_access
        .as_ref()
        .unwrap()
        .journal()
        .read(1, 64, 1 << 20)
        .events;
    let recorded = events
        .iter()
        .find(|event| event.kind.as_str() == "trade.order.placed")
        .expect("the call journaled");
    assert_eq!(
        recorded.actor.as_ref().expect("an actor is recorded").kind,
        quantick_control::wire::ActorKind::HumanUi
    );

    // The lend resolves the window's bound workspace after a rebind to
    // another native viewport, as presenting a second window does.
    let second = egui::ViewportId::from_hash_of("second-native-window");
    app.presentation.rebind(&app.runtime, second).unwrap();
    app.control_action(
        quantick_control_handlers::trade::FLATTEN_CAPABILITY_ID,
        quantick_control_handlers::trade::CAPABILITY_VERSION,
        crate::control::ActionOrigin::Human,
        serde_json::json!({}),
    )
    .expect("the flatten dispatches");
    assert!(
        app.active_tab().paper.working_orders().is_empty(),
        "the flatten reached the same desk"
    );
}

/// The report window paints every close the frame journaled, in that
/// frame.
///
/// The host re-reads its report at once only for the calls it shadows
/// (`on_trade`). A close journaled by a core method reached
/// through `DerefMut` only raises the account's flag, and `settle` answers
/// it. The simulator closes on prints, so the core's own `on_trade` stands in
/// here for every such method: the close is queued through `dispatch` and
/// filled by a print the host never sees. If the report paints before the
/// settle, it shows pre-close numbers for a frame.
#[test]
fn an_open_report_shows_a_close_in_the_frame_that_journaled_it() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    let dir = crate::scratch::ScratchDir::new("paper-report-same-frame");
    let print = |agg_id: u64, price: i64| quantick_engine::Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small ids") * 1000,
        price: rust_decimal::Decimal::from(price),
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    {
        let symbol = app.active_tab().core.symbol.clone();
        let paper = &mut app.active_tab_mut().paper;
        paper.redirect_history_dir(dir.path().to_path_buf());
        paper.set_symbol(&symbol);
        paper.seed(&print(0, 100));
        paper.market(quantick_engine::Side::Buy);
        paper.on_trade(&print(1, 100));
        assert!(paper.position_summary().is_some(), "a position is open");
        let (state, env) = paper.report_parts();
        state.open(&env);
    }
    run_frame(&mut app, &ctx);
    let painted = |app: &QuantickApp| {
        app.active_tab()
            .paper
            .report_state()
            .snapshot()
            .map(|snapshot| snapshot.rows.len())
    };
    assert_eq!(painted(&app), Some(0), "the report painted, empty");

    {
        let account = app.active_tab_mut().paper.account_mut();
        let events = account.dispatch(quantick_trading::Command::ClosePosition);
        assert!(events.is_empty(), "the close waits for the next print");
        quantick_paper::PaperAccount::on_trade(account, &print(2, 105));
    }
    run_frame(&mut app, &ctx);
    assert_eq!(
        painted(&app),
        Some(1),
        "the report painted the close in the frame that journaled it"
    );
}

/// The owner of a removed drawing is the pane that holds it, wherever the
/// keyboard focus sits: which side holds a selection is
/// `quantick_drawings::gesture::shared`'s
/// (`the_selection_side_is_the_focused_one_unless_another_holds_it`), so
/// the focus here is on the other pane, the case a slip would break.
fn drawing_owner_cleanup_case(operation: &str) {
    let (mut app, _events, _commands, _book) = test_app();
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    let setup_ctx = egui::Context::default();
    run_frame(&mut app, &setup_ctx);
    run_frame(&mut app, &setup_ctx);
    assert_eq!(app.active_tab().time_panes.len(), 1);
    let drawing = region(&mut app, pane::PaneSide::Flow, 105.0, 115.0);
    if operation == "redo" {
        let drawings = &mut app.active_tab_mut().flow_pane.drawings;
        assert_eq!(drawings.delete_all(), 1);
        assert!(drawings.undo(), "restore before arming the deletion redo");
    }
    let mut form =
        quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Sell);
    form.window = 3;
    form.min_range = "0".to_owned();
    form.on_break = "retest_limit".to_owned();
    arm(&mut app, pane::PaneSide::Flow, drawing, &form);
    let mut id = 0u64;
    bar(&mut app, &mut id, "110", "109");
    bar(&mut app, &mut id, "109", "108");
    bar(&mut app, &mut id, "108", "104");
    assert_eq!(
        app.active_tab().paper.working_orders().len(),
        1,
        "the retest limit rests"
    );

    // The other pane has its own drawing and armed instance, but no selection.
    // The owner is Flow even when keyboard focus is on Time(0).
    let other_id = armed_region(&mut app, pane::PaneSide::Time(0), 205.0, 215.0, &form);
    app.active_tab_mut().time_panes[0].drawings.select(None);
    app.active_tab_mut().flow_pane.drawings.select(Some(0));
    app.active_tab_mut().focus = pane::PaneSide::Time(0);
    assert_eq!(app.active_tab().drawing_side(), pane::PaneSide::Flow);
    assert_eq!(app.active_tab().focused_side(), app.active_tab().focus);
    let ctx = egui::Context::default();
    if operation == "delete_all" {
        resolve_drawing_response(
            &mut app,
            crate::surfaces::drawing_chrome::DrawingChromeAsk {
                delete_all: true,
                ..Default::default()
            },
            Instant::now(),
        );
    } else {
        let key = if operation == "undo" {
            egui::Key::Z
        } else {
            egui::Key::Y
        };
        let _ = ctx.test_pass(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::COMMAND),
                    key_press_with(key, egui::Modifiers::COMMAND),
                ],
                ..Default::default()
            },
            |ctx| {
                app.drawings
                    .with(&mut app.surfaces.drawing_chrome)
                    .handle_drawing_keys(
                        &mut crate::app::drawing_controller::DrawingAccess::new(
                            &mut app.runtime.tabs,
                        ),
                        &mut app.surfaces.toolrail,
                        &mut *app.audio.alerts,
                        ctx,
                        Instant::now(),
                        false,
                    );
            },
        );
    }
    assert!(
        app.active_tab().flow_pane.drawings.items().is_empty(),
        "owner drawing removed"
    );
    // Same-frame production drain, with no market print or new closed bar.
    app.active_tab_mut().apply_strategy_cleanup();
    assert!(
        app.active_tab().paper.working_orders().is_empty(),
        "no resting order survives its removed nonfocused drawing"
    );
    assert!(
        app.active_tab()
            .anchors_on(crate::pane::PaneSide::Flow)
            .is_empty(),
        "owner strategy removed immediately"
    );
    let other = &app.active_tab().time_panes[0];
    assert_eq!(other.drawings.items().len(), 1);
    assert_eq!(other.drawings.items()[0].id, other_id);
    assert!(
        (app.active_tab().anchors_on(crate::pane::PaneSide::Time(0)))
            .for_drawing(other_id)
            .is_some(),
        "other pane strategy untouched"
    );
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

/// The dotted echo segments `output` painted inside `pane`, as their y.
fn aim_echo_ys(output: &egui::FullOutput, pane: egui::Rect) -> Vec<f32> {
    fn walk(shape: &egui::Shape, pane: egui::Rect, color: egui::Color32, ys: &mut Vec<f32>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    walk(shape, pane, color, ys);
                }
            }
            egui::Shape::LineSegment { points, stroke }
                if stroke.color == color
                    && points[0].y == points[1].y
                    && points.iter().all(|point| pane.x_range().contains(point.x)) =>
            {
                ys.push(points[0].y);
            }
            _ => {}
        }
    }
    let color = crate::theme::side_color(quantick_engine::Side::Buy)
        .gamma_multiply(quantick_chart::paper_scene::AIM_ECHO_ALPHA);
    let mut ys = Vec::new();
    for clipped in &output.shapes {
        walk(&clipped.shape, pane, color, &mut ys);
    }
    ys
}

/// The buy chips `output` painted in `pane`'s price gutter, the strip
/// right of its plot, as their centre y: the hollow ones (a buy border on
/// the chart's ground, the echo's) or the solid ones (an order's, the aim's).
fn buy_gutter_chip_ys(output: &egui::FullOutput, pane: egui::Rect, hollow: bool) -> Vec<f32> {
    const GUTTER_PX: f32 = 90.0;
    let color = crate::theme::side_color(quantick_engine::Side::Buy);
    output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(chip)
                if (if hollow {
                    chip.fill == crate::theme::CANVAS && chip.stroke.color == color
                } else {
                    chip.fill == color
                }) && chip.rect.left() >= pane.right()
                    && chip.rect.right() <= pane.right() + GUTTER_PX =>
            {
                Some(chip.rect.center().y)
            }
            _ => None,
        })
        .collect()
}

/// The price at `y` on `side`'s axis, the inverse of `price_y`.
fn price_at_y(app: &QuantickApp, side: PaneSide, y: f32) -> f64 {
    let pane = app.active_tab().pane(side);
    let chart = pane.frame.chart_area.expect("the pane reported its rect");
    let auto = pane.frame.auto_range.expect("the pane fitted a range");
    let (lo, hi) = pane.price_view.resolve(auto);
    PriceScale::from_range(lo, hi, chart.top(), chart.bottom()).price_at(y)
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
    let ctx = egui::Context::default();
    let (mut app, _commands) = split_app(&ctx, 200);
    for (aimed, other) in [
        (PaneSide::Flow, PaneSide::Time(0)),
        (PaneSide::Time(0), PaneSide::Flow),
    ] {
        let rect = |app: &QuantickApp, side| {
            app.active_tab()
                .pane(side)
                .frame
                .chart_area
                .expect("the pane reported its rect")
        };
        // One echo level on `other`, at the price the hand aims at on `aimed`.
        let assert_echo = |app: &QuantickApp, output: &egui::FullOutput, hand: egui::Pos2| {
            let ys = aim_echo_ys(output, rect(app, other));
            assert!(ys.len() >= 8, "a dotted echo in {other:?}, got {ys:?}");
            assert!(ys.iter().all(|y| y == &ys[0]), "one level, got {ys:?}");
            // Within half a tick: the aim snaps, the hand does not.
            let echoed = price_at_y(app, other, ys[0]);
            let aimed_price = price_at_y(app, aimed, hand.y);
            let tick = f64::try_from(app.active_tab().paper.account().tick_size()).unwrap();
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
        let point = pane_point(&app, aimed) - egui::vec2(0.0, 40.0);
        let idle = move_chart_with(&mut app, &ctx, point, egui::Modifiers::NONE);
        assert!(
            aim_echo_ys(&idle, rect(&app, other)).is_empty(),
            "no aim, no echo in {other:?}"
        );

        let first = move_chart_with(&mut app, &ctx, point, shift);
        assert_echo(&app, &first, point);
        assert_chip(&app, &idle, &first);

        let released = move_chart_with(&mut app, &ctx, point, egui::Modifiers::NONE);
        assert!(
            aim_echo_ys(&released, rect(&app, other)).is_empty(),
            "the echo leaves {other:?} the frame the key is let go"
        );
    }
}
