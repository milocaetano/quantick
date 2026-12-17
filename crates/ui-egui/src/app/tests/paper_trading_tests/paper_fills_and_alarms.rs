use super::*;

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
    app.active_tab_mut().drain_feed(tab_id);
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
    app.active_tab_mut().drain_feed(tab_id);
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
    app.active_tab_mut().drain_feed(tab_id);
    app.apply_toolbar_action(ToolbarAction::PaperBuy);
    evt_tx.try_send(FeedEvent::Live(trade(4))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    let (text, _) = app.active_tab().paper.status_cell().expect("open");
    assert!(text.contains("LONG"), "the cell names the side: {text}");
    assert!(
        app.active_tab().paper.close_button_label().is_some(),
        "an open position grows the toolbar exit"
    );

    app.apply_toolbar_action(ToolbarAction::PaperClose);
    evt_tx.try_send(FeedEvent::Live(trade(6))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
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
    app.active_tab_mut().drain_feed(tab_id);
    app.apply_toolbar_action(ToolbarAction::PaperBuy);
    evt_tx.try_send(FeedEvent::Live(trade(4))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    let (text, _) = app.active_tab().paper.status_cell().expect("open");
    assert!(text.contains("LONG"), "the cell names the side: {text}");

    app.apply_toolbar_action(ToolbarAction::PaperReverse);
    evt_tx.try_send(FeedEvent::Live(trade(6))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    let (text, _) = app.active_tab().paper.status_cell().expect("open");
    assert!(text.contains("SHORT"), "the reverse filled short: {text}");
    assert_eq!(
        app.active_tab().paper.close_button_label().as_deref(),
        Some("Close 1 SHORT"),
        "the same size, the other way"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn one_ui_drain_uses_one_observation_for_single_and_batched_trades() {
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    let last_trade = trade(3);
    let received_at_ms = last_trade.timestamp_ms + 75;
    evt_tx.try_send(FeedEvent::Live(trade(1))).unwrap();
    evt_tx
        .try_send(FeedEvent::LiveBatch(vec![trade(2), last_trade]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().core.now.wall_ms = received_at_ms;
    app.active_tab_mut().drain_feed(tab_id);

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
    let recorder = quantick_shell_runtime::audio::RecordingAlerts::default();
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
    let clip = quantick_strategy::sound::AlertSound::in_category(
        quantick_strategy::sound::SoundCategory::Standard,
    )
    .next()
    .expect("a standard clip is shipped");
    form.alarm_sound = clip.token().to_owned();
    form.alarm_play_secs = Some(3);
    form.alarm_only = true;
    let drawing = armed_region(&mut app, pane::PaneSide::Flow, 100.0, 110.0, &form);
    assert_eq!(
        recorder.warmed_up(),
        vec![quantick_strategy::sound::Cue::cut_after(clip, 3)],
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
        vec![quantick_strategy::sound::Cue::cut_after(clip, 3)],
        "past the share the forming bar alarms, in the preset's own sound, cut \
             where the preset said"
    );
    let instance = app
        .active_tab()
        .anchors_on(crate::pane::PaneSide::Flow)
        .expect("the pane has held a strategy")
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
        .expect("the pane has held a strategy")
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
        .expect("the pane has held a strategy")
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
