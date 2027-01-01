use super::*;

/// The chrome speaks for the tab on screen and the pane in focus (§11):
/// - the status bar's price-scale hint follows the focused pane, while
///   provenance is the market's and never moves with focus;
/// - the latency split the provider publishes on its port reaches the tape
///   cell, and a provider that stops splitting takes it away;
/// - the status bar names the market on screen, not the first one;
/// - one dead terminal stalls every MetaTrader tab at once, and the feed
///   popup belongs to the tab whose chip opened it: it is a glance, not a
///   mode, so leaving the chart puts it away;
/// - a recording in a background tab keeps its own clock but claims none of
///   the chrome.
#[test]
fn the_chrome_speaks_for_the_active_tab_and_the_focused_pane() {
    let (mut h, _commands) = split_harness(200);
    let time = h.state_mut().active_tab_mut().pane_mut(PaneSide::Time(0));
    assert!(time.pv_mut().set_manual_range(99.0, 103.0));
    let status_on = |h: &mut AppHarness, side| {
        let point = pane_point(h.state(), side);
        click_at(h, point);
        h.state().status_model()
    };
    let flow_status = status_on(&mut h, PaneSide::Flow);
    let time_status = status_on(&mut h, PaneSide::Time(0));
    assert!(flow_status.price_auto, "the flow pane still auto-fits");
    assert!(!time_status.price_auto, "the time pane was set by hand");
    assert_eq!(
        (flow_status.symbol, flow_status.venue),
        (time_status.symbol, time_status.venue),
        "provenance is the market's and never moves with focus"
    );

    let (latency_tx, latency) = tokio::sync::watch::channel(None);
    let (mut handle, _ends) = stub_feed();
    handle.latency = latency;
    h.state_mut().active_tab_mut().attach_for_test(handle);
    let split = quantick_sources::timing::FeedLatency {
        arrival_lag_ms: 40,
        source_lag_ms: Some(30),
        source_lag_peak_ms: Some(35),
        transport_lag_ms: Some(10),
        hop: Some("MT5"),
        prints: 64,
    };
    latency_tx.send(Some(split)).unwrap();
    h.step();
    assert_eq!(h.state().status_model().feed_latency, Some(split));
    latency_tx.send(None).unwrap();
    h.step();
    assert_eq!(h.state().status_model().feed_latency, None);

    assert_eq!(h.state().status_model().symbol, "TESTUSDT");
    let _second = open_second_tab_on(&mut h, "ETHUSDT");
    assert_eq!(h.state().status_model().symbol, "ETHUSDT");
    h.state_mut().apply_tab_action(TabAction::Activate(0));
    assert_eq!(h.state().status_model().symbol, "TESTUSDT");

    for tab in h.state_mut().runtime.tabs.iter_mut() {
        tab.link.forced_stall = Some(quantick_sources::stall::ForcedStall::Silent);
    }
    h.step();
    let popup_open = |h: &AppHarness| h.state().chrome_reads().feed_popup_open();
    let chip = |h: &AppHarness| h.state().chrome_reads().feed_drawn().chip;
    let corner = chip(&h).expect("the corner is up");
    click_at(&mut h, corner.center());
    assert!(popup_open(&h), "opened on the first chart");
    h.state_mut().runtime.tabs.select(1);
    h.step();
    assert!(
        chip(&h).is_some(),
        "the second chart is stalled too, so it has its own corner"
    );
    assert!(!popup_open(&h), "but nobody pressed that corner");
    h.state_mut().runtime.tabs.select(0);
    h.step();
    assert!(
        !popup_open(&h),
        "and leaving the chart put it away, the way clicking elsewhere does"
    );
    assert!(
        chip(&h).is_some(),
        "the corner itself stays: the feed is still stalled"
    );

    let text = "# quantick,csv,1\n# symbol=WINJ26\n# timezone=-03:00\n\
                Date,Time,Price,Volume,Side\n\
                2026-03-16,10:01:08.000,182035,12,B\n";
    let session = quantick_replay::Session::from_text(
        std::path::Path::new("WINJ26_2026-03-16.csv"),
        text,
        quantick_replay::ParseOptions::default(),
    )
    .expect("fixture session parses");
    with_config(h.state_mut(), |tab, config| {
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
    h.step();
    let texts = painted_text(h.output());
    assert!(
        texts.iter().any(|text| text.contains("WINJ26")),
        "the active tab's session is named on screen: {texts:?}"
    );
    assert!(h.state().status_model().replay.is_some());
    h.state_mut().apply_tab_action(TabAction::Activate(1));
    h.step();
    assert!(
        h.state().runtime.tabs[0].link.replay.is_some(),
        "the background tab is still the one holding the recording"
    );
    assert!(
        h.state().status_model().replay.is_none(),
        "no transport for a tab that is not on screen"
    );
}

/// A mark shared to All charts reaches the pane beside it on the same layout,
/// and switching sharing off takes the copy away again. The inspector's All
/// windows switch puts a mark on a pane showing another layout at once, lent
/// by its own pane and never copied into the other layout's set; with no pane
/// on its layout left, the store lends it to every pane; switched off, it
/// leaves at once.
#[test]
fn a_shared_mark_reaches_a_neighbour_pane_lent_not_copied_and_leaves_when_unshared() {
    let (mut h, _commands) = split_harness(200);
    let time = PaneSide::Time(0);
    place_level(h.state_mut(), time, 101.0);
    set_scope_on(h.state_mut(), time, DrawingScope::AllCharts);
    h.step();
    let shared = drawing_strokes(h.output());
    set_scope_on(h.state_mut(), time, DrawingScope::ThisChart);
    h.step();
    let alone = drawing_strokes(h.output());
    assert!(
        alone < shared,
        "unsharing must take the foreign copy away: {shared} -> {alone}"
    );
    (h.state_mut().active_tab_mut().pane_mut(time).drawings).delete_all();

    let point = pane_point(h.state(), time);
    click_at(&mut h, point);
    let first = (h.state().active_tab().pane(time).layout.layout_id()).expect("a layout");
    let levels = (h.state_mut().layout_adapter().create_layout(Some("levels"))).expect("second");
    h.step();
    place_level(h.state_mut(), time, 100.0);
    set_scope_on(h.state_mut(), time, DrawingScope::AllCharts);
    h.step();
    let painted_on = |app: &QuantickApp, side: PaneSide| {
        let tab = app.active_tab();
        let viewer = tab.pane(side).drawings.layout();
        let lent = tab.mirror_owners(side.index()).map(|owner| {
            let owner = tab.pane_at(owner).expect("owner");
            owner.drawings.lent_to(viewer).count()
        });
        let stored = tab.core.lent_marks.source();
        let stored = stored.drawings.lent_to(viewer).count();
        tab.pane(side).drawings.shown_count() + lent.sum::<usize>() + stored
    };
    let painted = |app: &QuantickApp| painted_on(app, PaneSide::Flow);
    let own = |app: &QuantickApp| app.active_tab().pane(time).drawings.shown_count();
    assert_eq!(own(h.state()), 1, "its own pane shows it");
    assert_eq!(painted(h.state()), 0, "the flow pane shows another layout");

    let toggle = |app: &mut QuantickApp| {
        app.active_tab_mut().pane_mut(time).drawings.select(Some(0));
        let ask = crate::surfaces::drawing_chrome::DrawingChromeAsk {
            toggle_selected: quantick_ui_model::drawing_chrome::SelectionToggles {
                all_windows: true,
                ..Default::default()
            },
            ..Default::default()
        };
        resolve_drawing_response(app, ask, std::time::Instant::now());
    };
    toggle(h.state_mut());
    h.step();
    assert_eq!(
        painted(h.state()),
        1,
        "All windows reaches the other layout"
    );
    let flow = &h.state().active_tab().pane(PaneSide::Flow).drawings;
    assert_eq!(flow.shown_count(), 0, "lent, never copied");
    // A press beside the lent mark whose own frame ends on it takes none of it.
    let y = price_y(h.state(), PaneSide::Flow, 100.0);
    let on = egui::pos2(pane_point(h.state(), PaneSide::Flow).x, y);
    let onto = || vec![egui::Event::PointerMoved(on)];
    let flick = [press_at(on - egui::vec2(60.0, 40.0), true), onto()].concat();
    let taken = |app: &QuantickApp| app.active_tab().pane(time).drawings.selected();
    (h.state_mut().active_tab_mut().pane_mut(time).drawings).select(None);
    step_with(&mut h, [flick, onto(), press_at(on, false)]);
    let after = (taken(h.state()), drawings_on(h.state(), time));
    assert_eq!(after, (None, vec![100.0]), "neither selected nor moved");
    // Past a double click, the hand is back on the mark's own pane.
    h.run_steps(30);
    click_at(&mut h, point);

    let tab = h.state().runtime.tabs.active_id();
    let switch = |app: &mut QuantickApp, to| {
        let switched = app.layout_adapter().switch_pane_layout(tab, time, to);
        switched.expect("switched");
    };
    switch(h.state_mut(), first);
    h.step();
    for side in [PaneSide::Flow, time] {
        assert_eq!(
            painted_on(h.state(), side),
            1,
            "no pane holds levels: {side:?}"
        );
        let own = h.state().active_tab().pane(side).drawings.shown_count();
        assert_eq!(own, 0, "lent, never copied: {side:?}");
    }
    switch(h.state_mut(), levels);
    h.step();

    toggle(h.state_mut());
    h.step();
    assert_eq!(painted(h.state()), 0, "switched off, it leaves at once");
}

/// A position parked on a full-width canvas has to survive the canvas
/// being split under it: the bar is repaired into the pane the selection
/// lives on, never left hovering over its neighbour or off the view — and
/// the point the hand chose is repaired for drawing, never overwritten.
#[test]
fn a_parked_context_bar_is_repaired_into_the_pane_it_reappears_on() {
    let mut h = app_harness(app_with_history(200).0, TEST_WINDOW);
    let line = place_drawing(&mut h, "horizontal-line", &[egui::pos2(700.0, 300.0)]);
    h.state_mut().surfaces.toolrail.arm(Tool::Pointer);
    h.state_mut().drawing_pane_mut().drawings.select(Some(line));
    h.step();

    // Parked far to the right of what either pane of a split will offer.
    let parked = egui::pos2(1200.0, 780.0);
    let app = h.state_mut();
    app.surfaces
        .drawing_chrome
        .context_bar_mut()
        .set_manual(parked);
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    // Blank the mirror first: it is written only when the bar reaches
    // `show`, and every early return leaves the previous frame's value —
    // here the full-width rect, which would satisfy the assertion below
    // with the repair never having run.
    app.surfaces.drawing_chrome.edit().forget_context_bar_rect();
    h.run_steps(2);

    let app = h.state();
    let chart = app
        .active_tab()
        .drawing_pane()
        .frame
        .chart_area
        .expect("the pane holding the selection drew")
        .egui();
    let bar = app
        .surfaces
        .drawing_chrome
        .context_bar_rect()
        .expect("the bar is still up");
    assert!(
        chart.contains_rect(bar),
        "the parked bar is repaired into {chart:?}, drawn at {bar:?}"
    );
    assert_eq!(
        app.surfaces.drawing_chrome.context_bar().manual_position(),
        Some(parked),
        "and the point the hand chose survives the repair"
    );
}

/// Tabs on one window:
/// - the `+`'s picker opens a market as the active tab, with ids of its own;
/// - `Ctrl+Tab` walks the strip and wraps;
/// - the window's drain feeds a tab off screen (§11: switching never tears a
///   feed down), counts it as its own ingest, and mirrors the window's
///   history target into a tab that never pressed;
/// - closing a tab activates a neighbour and drops its market, workers
///   included, and the survivor still draws;
/// - `Ctrl+W` closes, `Ctrl+T` opens the picker, and the last tab stays.
///
/// The walk is the arrangement's
/// `cycles_wrap_and_clamped_restore_selection_keeps_literal_position`, the
/// neighbour its `close_preserves_position_instead_of_selected_identity`. A
/// tab that pressed keeps its own target: `HistoryRun`'s
/// `the_main_click_repeats_this_tabs_last_action`, and `drawings_tests`'
/// `a_run_in_flight_keeps_its_target_when_the_default_changes`.
#[test]
fn tabs_open_ingest_in_the_background_close_and_answer_their_shortcuts() {
    let ctx = egui::Context::default();
    let ctrl = |app: &mut QuantickApp, key| {
        let press = vec![key_press_with(key, egui::Modifiers::CTRL)];
        run_frame_with_modifiers(app, &ctx, press, egui::Modifiers::CTRL);
    };
    let (mut app, _cmd_rx) = app_with_history(100);
    assert_eq!(app.runtime.tabs.len(), 1, "quantick opens on one tab");
    assert_eq!(app.active_tab().core.symbol, "TESTUSDT");
    let first = app.runtime.tabs.active_id();
    let ends = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let second = app.runtime.tabs.active_id();
    assert_eq!(app.runtime.tabs.len(), 2);
    assert_eq!(
        app.runtime.tabs.active_index(),
        1,
        "the new tab is the one you land on"
    );
    assert_eq!(app.active_tab().core.symbol, "ETHUSDT");
    assert_ne!(first, second, "ids are handed out, never reused");
    // Pane ids namespace egui state; two tabs sharing one would share a
    // drag the moment both had been on screen.
    let flow_ids = |app: &QuantickApp| {
        (
            app.runtime.tabs[0].flow_pane.id,
            app.runtime.tabs[1].flow_pane.id,
        )
    };
    assert_ne!(flow_ids(&app).0, flow_ids(&app).1);
    // The picker's choice is honoured, not the config default.
    let texts = painted_text(&run_frame(&mut app, &ctx));
    assert!(
        texts.iter().any(|text| text.contains("ETHUSDT")),
        "the strip names the market it opened; painted: {texts:?}"
    );

    ctrl(&mut app, egui::Key::Tab);
    assert_eq!(
        app.runtime.tabs.active_index(),
        0,
        "Ctrl+Tab moves forward one, wrapping from the last"
    );

    // Push into the background tab's own channel, then run the window's
    // drain — not that tab's, which would prove nothing about the loop.
    let before = app.runtime.tabs[1].flow_pane.series.state.trades().len();
    let counted = app.health.trades_since_summary;
    for id in 900..905 {
        ends.events.try_send(FeedEvent::Live(trade(id))).unwrap();
    }
    app.runtime.history.history_reach = history_reach::HistoryReach::Sessions(3);
    app.drain_tabs();
    assert_eq!(
        app.runtime.tabs[1].flow_pane.series.state.trades().len(),
        before + 5,
        "a tab off screen still takes in what its feed sent"
    );
    assert_eq!(
        app.health.trades_since_summary,
        counted + 5,
        "and the window counts them as its own ingest"
    );
    assert_eq!(
        app.runtime.tabs[1].core.session.main_history_reach(),
        history_reach::HistoryReach::Sessions(3),
        "a tab that never pressed follows the window"
    );

    // A slot on the tab about to close, so the bookkeeping has something
    // to lose with it, and a flush proves its worker is answering now.
    app.apply_tab_action(TabAction::Activate(1));
    app.apply_toolbar_action(ToolbarAction::AddNative("native.cvd"));
    let registered = |app: &QuantickApp| {
        let kinds = app.runtime.indicators.registry.slot_kinds();
        kinds.iter().any(|(owner, _)| owner.tab == second)
    };
    assert!(registered(&app));
    app.active_tab_mut().flow_pane.indicator_worker.flush();
    app.apply_tab_action(TabAction::Close(1));
    let answer = quantick_session::close_queue::CloseAnswer::CloseWithoutSaving;
    let answer = quantick_session::workspace_menu::WorkspaceCommand::AnswerClose(answer);
    app.owners().workspace_row(answer);
    assert_eq!(app.runtime.tabs.active_id(), first);
    assert!(!registered(&app), "its indicator bookkeeping went with it");
    // Its workers' run loops end when the channels they hold disconnect.
    assert!(
        ends.events.is_closed(),
        "closing drops the runtime receiver"
    );
    let texts = painted_text(&run_frame(&mut app, &ctx));
    assert!(
        has_price_axis(&texts),
        "the surviving tab keeps drawing: {texts:?}"
    );

    let _third = open_second_tab(&mut app, &ctx, "BTCUSDT");
    ctrl(&mut app, egui::Key::W);
    assert_eq!(app.runtime.tabs.len(), 1, "Ctrl+W closes the active tab");
    // A window with no market has nothing to draw.
    app.apply_tab_action(TabAction::Close(0));
    assert_eq!(app.runtime.tabs.len(), 1, "the last tab is not closable");
    ctrl(&mut app, egui::Key::T);
    assert!(
        app.surfaces.market_palette.model_state.is_open(),
        "Ctrl+T opens the picker"
    );
}

/// The registered loader result reaches the active host tab, then the frame
/// clears the mirrored wait without publishing that payload a second time.
/// The stage order is `frame_plan`'s `MirrorLoadingWaits` row.
#[test]
fn replay_loaded_payload_opens_active_tab_and_clears_host_wait() {
    use quantick_ui_model::replay_browser::Intent;
    let root = crate::scratch::ScratchDir::new("replay-browser-host");
    let instrument = root.join("WINJ26");
    std::fs::create_dir_all(&instrument).unwrap();
    std::fs::write(instrument.join("20260316.csv"),
        "# quantick-replay 1\n# symbol=WINJ26\n# timezone=+00:00\nDate,Time,Price,Volume,Side\n2026-03-17,10:00:00.000,100,1,B\n").unwrap();
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let browser = &mut app.surfaces.replay_browser;
    browser.dispatch(Intent::SetFolderDraft(root.display().to_string()));
    browser.dispatch(Intent::StageDayBefore(false));
    browser.open_browser();
    browser.dispatch(Intent::LoadSelected);
    assert!(browser.is_loading());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.active_tab().link.replay.is_none() {
        run_frame(&mut app, &ctx);
        assert!(
            std::time::Instant::now() < deadline,
            "host receives real CSV completion"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let opened = |app: &QuantickApp| {
        (app.active_tab().link.replay.as_ref()).map(|link| link.session.clone())
    };
    let waiting =
        |app: &QuantickApp| (app.active_tab().loading).is_active(LoadingTask::ReplaySession);
    let session = opened(&app).expect("opened");
    assert_eq!(session.symbol, "WINJ26");
    // The replay's lock counts the recording's day, not its print's date.
    {
        use quantick_paper::trading_lock::{LockHandle, LockRules, TradingLock};
        let tab = app.runtime.tabs.active_index();
        let paper = &mut app.runtime.tabs.runtime_mut(tab).paper;
        let account = paper.account_mut();
        let mut account = account.borrow_mut();
        account.set_trading_lock(LockHandle::new(TradingLock::new(
            LockRules::default(),
            None,
        )));
        account.seed(&quantick_engine::Trade {
            agg_id: 0,
            timestamp_ms: session.day_start_ms(),
            price: rust_decimal::Decimal::from(100),
            quantity: rust_decimal::Decimal::ONE,
            side: quantick_engine::Side::Buy,
        });
        let lock = account.lock_on(quantick_paper::route::Route::Sim).expect("its own");
        assert_eq!(lock.report().session_date.as_deref(), Some("2026-03-16"));
    }
    assert!(
        app.runtime.tabs[0].link.replay.is_none(),
        "background tab receives no Open"
    );
    assert!(!app.surfaces.replay_browser.is_loading());
    assert!(
        waiting(&app),
        "MirrorLoadingWaits precedes ReplayBrowser and sampled the pending load"
    );
    for _ in 0..3 {
        run_frame(&mut app, &ctx);
        assert!(
            !waiting(&app),
            "the next frame mirrors the completed load and keeps the wait clear"
        );
        assert!(
            std::sync::Arc::ptr_eq(&session, &opened(&app).expect("still open")),
            "completed payload is not reopened"
        );
    }
}
