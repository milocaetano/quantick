use super::*;

#[test]
fn the_load_older_hook_keeps_its_action_while_opening_history_is_publishing() {
    let (mut app, events, mut commands, _book) = test_app();
    while commands.try_recv().is_ok() {}
    let tab_id = app.runtime.tabs.active_id();
    for pane in app.active_tab_mut().panes_mut() {
        pane.hold_history_publication(true);
    }
    // MT5 opens the feed with an empty reply, then translates its initial
    // bridge backfill into HistoryPrepended while an early live print lands.
    events.try_send(FeedEvent::Backfilled(Vec::new())).unwrap();
    events
        .try_send(FeedEvent::HistoryPrepended(
            (0..60_000).map(trade).collect(),
        ))
        .unwrap();
    events.try_send(FeedEvent::Live(trade(60_000))).unwrap();
    app.active_tab_mut().drain_feed(tab_id);
    assert!(app.active_tab().flow_pane.slots() > 0);
    assert!(app.active_tab().flow_pane.history_pending());
    assert!(
        app.active_tab()
            .loading
            .is_active(LoadingTask::HistoryRebuild)
    );
    assert!(!app.active_tab().loading.is_active(LoadingTask::History));
    app.chrome.harness.arm_load_older(1, 10);
    quantick_shell_runtime::tab_hooks::apply_load_older(
        &mut app.chrome.harness,
        &mut app.runtime.tabs,
        &app.config,
    );
    assert!(commands.try_recv().is_err());
    assert_eq!(
        app.chrome.harness.load_older_remaining(),
        Some((1, 10)),
        "early live bars must not consume an action refused during publication"
    );

    for pane in app.active_tab_mut().panes_mut() {
        pane.hold_history_publication(false);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while app.active_tab().flow_pane.history_pending() {
        app.active_tab_mut().drain_feed(tab_id);
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    quantick_shell_runtime::tab_hooks::apply_load_older(
        &mut app.chrome.harness,
        &mut app.runtime.tabs,
        &app.config,
    );
    assert!(matches!(
        commands.try_recv(),
        Ok(FeedCommand::LoadOlder { .. })
    ));
    assert_eq!(app.chrome.harness.load_older_remaining(), None);
}

#[test]
fn repeated_history_requests_are_coalesced_while_one_reply_is_outstanding() {
    let (mut app, events, mut commands, _book) = test_app();
    let config = app.tab_reads().config().clone();
    let tab_id = app.runtime.tabs.active_id();
    events
        .try_send(FeedEvent::Backfilled((1..=10).map(trade).collect()))
        .unwrap();
    app.active_tab_mut().drain_feed(tab_id);
    for _ in 0..10 {
        app.active_tab_mut().request_older_history(&config);
    }
    let mut requests = 0;
    while let Ok(command) = commands.try_recv() {
        if matches!(command, FeedCommand::LoadOlder { .. }) {
            requests += 1;
        }
    }
    assert_eq!(requests, 1);
    assert_eq!(app.active_tab().loading.count(LoadingTask::History), 1);
}

#[test]
fn large_history_publishes_coherent_panes_and_preserves_the_live_tail() {
    let (mut app, events, _commands, _book) = test_app();
    app.active_tab_mut()
        .time_panes
        .push(crate::pane::ChartPane::time(999, 60_000));
    let tab_id = app.runtime.tabs.active_id();
    events
        .try_send(FeedEvent::Backfilled(
            (50_000..100_000).map(trade).collect(),
        ))
        .unwrap();
    app.active_tab_mut().drain_feed(tab_id);
    events
        .try_send(FeedEvent::HistoryPrepended(
            (0..50_000).map(trade).collect(),
        ))
        .unwrap();
    app.active_tab_mut().drain_feed(tab_id);
    events.try_send(FeedEvent::Live(trade(100_000))).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        app.active_tab_mut().drain_feed(tab_id);
        let tab = app.active_tab();
        let flow = tab.flow_pane.series.state.trades().len();
        let time = tab.time_panes[0].series.state.trades().len();
        assert_eq!(flow, time, "panes publish the same source in one drain");
        if flow == 100_001 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the bounded recut completed"
        );
        std::thread::yield_now();
    }
    let tab = app.active_tab();
    assert!(!tab.loading.is_active(LoadingTask::HistoryRebuild));
    assert!(!tab.loading.is_active(LoadingTask::History));
    assert_eq!(
        tab.flow_pane.series.state.trades()[0].agg_id,
        trade(0).agg_id
    );
    assert_eq!(
        tab.flow_pane.series.state.trades().last().unwrap().agg_id,
        trade(100_000).agg_id
    );
}

#[test]
fn mixed_size_panes_share_admission_and_settle_the_history_reply_once() {
    let (mut app, events, _commands, _book) = test_app();
    let tab = app.active_tab_mut();
    tab.time_panes.clear();
    tab.time_panes
        .push(crate::pane::ChartPane::time(999, 60_000));
    tab.flow_pane
        .ingest_backfill(&(100..105).map(trade).collect::<Vec<_>>());
    tab.time_panes[0].ingest_backfill(&(100..60_100).map(trade).collect::<Vec<_>>());
    tab.loading.set_active(LoadingTask::History, true);
    let tab_id = app.runtime.tabs.active_id();
    events
        .try_send(FeedEvent::HistoryPrepended((0..100).map(trade).collect()))
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        app.active_tab_mut().drain_feed(tab_id);
        let tab = app.active_tab();
        let flow_added = tab.flow_pane.series.state.trades().len() - 5;
        let time_added = tab.time_panes[0].series.state.trades().len() - 60_000;
        assert_eq!(
            flow_added, time_added,
            "the small pane waits for the large pane"
        );
        // The reply ends the request's wait at once; the panes publish
        // together when the shared recut lands.
        if !tab.loading.is_active(LoadingTask::History)
            && !tab.flow_pane.history_pending()
            && !tab.time_panes[0].history_pending()
        {
            assert_eq!(flow_added, 100);
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the flow-owned reply must settle"
        );
        std::thread::yield_now();
    }
}
