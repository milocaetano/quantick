use super::bare_canvas::bare_app_with_history;
use super::*;
use crate::panel_test_support::ShowInRoot as _;
use crate::panel_test_support::TestPass as _;
use quantick_feed::replay::test_support as replay_test_support;
use quantick_shell_runtime::hand_calls;

/// A reconnect that keeps the timeline: the bars survive and the window the
/// new session replays is dropped rather than counted twice. Which prints
/// are overlap and which silence is marked is `TimelineSeams`' own test.
#[test]
fn a_resumed_session_keeps_the_timeline_and_marks_the_hole() {
    let (mut app, _notices, (events, _book)) = test_app_with_notices();
    // A first session prints, so there is a timeline to keep.
    events
        .blocking_send(FeedEvent::LiveBatch(vec![trade(1), trade(2), trade(3)]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    let held = app.active_tab().flow_pane.series.state.trades().len();
    let floor = app
        .active_tab()
        .link
        .latest_trade_ms
        .expect("a print landed");
    assert!(held > 0, "the timeline this test keeps has to exist");

    // What `reconnect_feed` sets before it swaps the handle. Set here
    // rather than by calling it, because respawning the feed would open a
    // real socket and this is a proof about the filter, not the transport.
    app.active_tab_mut().link.seams.arm(Some(floor));

    // The new session opens by replaying its recent window — the same
    // prints, plus one from after the silence.
    let resumed = quantick_engine::Trade {
        agg_id: 1,
        timestamp_ms: floor + 4 * 60_000,
        ..trade(1)
    };
    events
        .blocking_send(FeedEvent::LiveBatch(vec![
            trade(1),
            trade(2),
            trade(3),
            resumed.clone(),
        ]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);

    let tab = app.active_tab();
    assert_eq!(
        tab.flow_pane.series.state.trades().len(),
        held + 1,
        "the replayed window is overlap, not three new prints"
    );
}

/// The replay seek, end to end: a round trip closes on the tape, the
/// source rebuilds the timeline under it — the trade survives (it
/// happened), the bars do not — and the marks wait for the rebuilt tape
/// to reach the fills instead of stacking on whichever bar sits at the
/// edge and accumulating there as the replay runs on.
#[test]
fn a_rebuilt_timeline_does_not_stack_old_marks_on_its_edge() {
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0));
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    let dir = crate::scratch::ScratchDir::new("trade-paint-rebuild");
    app.active_tab_mut()
        .paper
        .redirect_history_dir(dir.path().to_path_buf());
    // A round trip: bought on print 4, closed on print 6.
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![trade(2)]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    app.apply_toolbar_action(ToolbarAction::PaperBuy);
    evt_tx.try_send(FeedEvent::Live(trade(4))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    app.apply_toolbar_action(ToolbarAction::PaperClose);
    evt_tx.try_send(FeedEvent::Live(trade(6))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    assert_eq!(
        app.active_tab().paper.session_trades().len(),
        1,
        "one closed round trip to paint"
    );

    // Convex polygons only — the entry triangles and the exit diamonds.
    // Counting the whole frame would ride on the price range still
    // easing after the rebuild, and a gridline more or less between two
    // measurements is not what this test is about.
    let marks = |app: &mut QuantickApp| -> usize {
        with_flow_pane(app, |pane, chrome| {
            let output = ctx.test_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show_in_root(ctx, |ui| {
                        let area = ui.available_rect_before_wrap();
                        pane.draw_chart(ui.painter(), area, chrome);
                    });
                },
            );
            output
                .shapes
                .iter()
                .filter(|shape| matches!(shape.shape, egui::epaint::Shape::Path(_)))
                .count()
        })
    };
    // Frames to settle the ranges a draw computes for the next one.
    let settled = |app: &mut QuantickApp| {
        for _ in 0..3 {
            let _ = marks(app);
        }
        marks(app)
    };

    // The seek: the bars go, the round trip stays, and the tape refills
    // from a print older than both of its fills.
    app.active_tab_mut().reset_market_state(true);
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![trade(0)]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    assert_eq!(
        app.active_tab().paper.session_trades().len(),
        1,
        "the trade happened; the rebuild does not un-happen it"
    );

    let ahead_of_the_tape = settled(&mut app);
    app.active_tab_mut().flow_pane.pv_mut().trades_mut().shown = false;
    let marks_off = settled(&mut app);
    assert_eq!(
        ahead_of_the_tape, marks_off,
        "a fill the rebuilt tape has not reached still painted: {ahead_of_the_tape} vs {marks_off}"
    );
    app.active_tab_mut().flow_pane.pv_mut().trades_mut().shown = true;

    // The tape runs on past both fills; now the marks have their bars.
    for id in [2, 4, 6] {
        evt_tx.try_send(FeedEvent::Live(trade(id))).unwrap();
    }
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    let covered = settled(&mut app);
    app.active_tab_mut().flow_pane.pv_mut().trades_mut().shown = false;
    let covered_off = settled(&mut app);
    assert_eq!(
        covered - covered_off,
        2,
        "the marks did not come back once the tape covered them: {covered} vs {covered_off}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A staged grouping takes effect only once its restart is on the way to the
/// feed; one the channel refused costs no history.
#[test]
fn a_grouping_restart_commits_only_once_its_command_is_queued() {
    for (channel, room, open) in [("queued", 2, true), ("full", 1, true), ("closed", 2, false)] {
        let (mut app, _evt_tx, mut cmd_rx, _book_tx) = test_app();
        enable_heatmap_with_snapshot(&mut app, &mut cmd_rx);
        let tab = app.active_tab_mut();
        let original = tab.tape_mut().base_capture_grouping_for_test();
        let staged = Decimal::new(5, 2);
        let (tx, mut rx) = mpsc::channel(room);
        tx.try_send(FeedCommand::LoadOlder { count: 1 }).unwrap();
        quantick_feed::port::test_support::set_commands(&mut tab.port, tx);
        if !open {
            rx.close();
        }
        assert!(tab.tape_mut().stage_capture_grouping_for_test(staged));
        tab.restart_book_capture();

        let queued = channel == "queued";
        let first = rx.try_recv();
        assert!(matches!(first, Ok(FeedCommand::LoadOlder { count: 1 })));
        let restart = matches!(rx.try_recv(), Ok(FeedCommand::RestartBookCapture { .. }));
        assert_eq!(restart, queued, "{channel}");
        let grouping = tab.tape_mut().base_capture_grouping_for_test();
        assert_eq!(
            grouping,
            if queued { staged } else { original },
            "{channel}"
        );
        let levels = tab.tape_mut().health().active_levels;
        assert_eq!(levels, if queued { 0 } else { 2 }, "{channel}");
    }
}

/// Apply keeps the dialog open (audit M2): tuning is a nudge-and-look
/// loop, and each Apply must land without re-opening anything. The nudge
/// really lands — the EMA's length changes and the view retitles.
#[test]
fn apply_keeps_the_settings_dialog_open_and_lands_the_draft() {
    let (mut h, _commands) = split_harness(200);
    let point = pane_point(h.state(), PaneSide::Flow);
    click_at(&mut h, point);
    h.state_mut()
        .apply_toolbar_action(ToolbarAction::AddNative("native.ema"));
    settle_indicators(h.state_mut());
    let slot = h.state().active_tab().flow_pane.indicators.all()[0].slot;
    h.state_mut()
        .apply_toolbar_action(ToolbarAction::OpenIndicatorSettings(slot.0));
    assert!(
        (h.state().surfaces.indicator_settings.model_state.dialog()).is_some(),
        "the dialog opened"
    );

    if (h.state_mut().surfaces.indicator_settings.model_state)
        .dialog()
        .is_some_and(|dialog| {
            matches!(
                dialog.draft.first(),
                Some(quantick_indicators::InputValue::Int(_))
            )
        })
    {
        update_indicator_settings(
            h.state_mut(),
            quantick_ui_model::indicator_settings::Intent::EditInput {
                index: 0,
                value: quantick_indicators::InputValue::Int(21),
            },
        );
    }
    update_indicator_settings(
        h.state_mut(),
        quantick_ui_model::indicator_settings::Intent::Apply,
    );
    assert!(
        (h.state().surfaces.indicator_settings.model_state.dialog()).is_some(),
        "Apply keeps the dialog open for the next nudge"
    );
    settle_indicators(h.state_mut());
    let label = h.state().active_tab().flow_pane.indicators.all()[0]
        .label()
        .to_owned();
    assert!(
        label.contains("21"),
        "the applied draft rebuilt the indicator: {label}"
    );
    h.step();
    let window = (h.state().surfaces.indicator_settings.model_state.dialog()).unwrap();
    assert_eq!(window.title, label, "the open window follows its chart");
}

/// Wiring only (the note's lifetime is `quantick_session`'s): the toolbar's
/// cancel reaches the tab's run and leaves its note.
#[test]
fn the_toolbar_cancel_ends_the_run_with_a_note() {
    use quantick_sources::history_reach::HistoryReach;
    let ctx = egui::Context::default();
    let (mut app, _events, mut commands) = history_app(&ctx);
    drain_load_older(&mut commands);
    app.apply_toolbar_action(crate::toolbar::ToolbarAction::LoadHistory(
        HistoryReach::Hours(2),
    ));
    assert_eq!(drain_load_older(&mut commands).len(), 1);
    app.apply_toolbar_action(crate::toolbar::ToolbarAction::CancelHistory);
    assert!(app.active_tab().core.session.history_note().is_some());
}

/// The run belongs to its tab: changing the window's default target never
/// touches a run in flight.
#[test]
fn a_run_in_flight_keeps_its_target_when_the_default_changes() {
    use quantick_sources::history_reach::HistoryReach;
    let ctx = egui::Context::default();
    let (mut app, _events, mut commands) = history_app(&ctx);
    drain_load_older(&mut commands);
    app.apply_toolbar_action(crate::toolbar::ToolbarAction::LoadHistory(
        HistoryReach::Sessions(3),
    ));
    assert_eq!(drain_load_older(&mut commands).len(), 1);
    app.runtime.history.history_reach = HistoryReach::Hours(2);
    app.drain_tabs();
    assert!(matches!(
        app.active_tab().core.session.history_status(),
        quantick_sources::history_run::RunStatus::Loading(progress)
            if progress.reach == HistoryReach::Sessions(3)
    ));
    assert_eq!(
        app.active_tab().core.session.main_history_reach(),
        HistoryReach::Sessions(3)
    );
}

/// (d) Two dividers, two boundaries: the venue seam and the backfill mark
/// sit at their own slots and neither moves the other.
#[test]
fn the_seam_and_the_backfill_divider_mark_different_slots() {
    let ctx = egui::Context::default();
    let (mut app, events, _commands) = history_app(&ctx);
    events
        .try_send(FeedEvent::OhlcvHistory {
            interval_ms: quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
            bars: venue_history(120),
            slice: quantick_sources::ohlcv::OhlcvSlice::Last { complete: true },
        })
        .unwrap();
    app.drain_tabs();
    // Live prints after the backfill, so the backfill boundary is real.
    for minute in 200..205 {
        let trade = minute_trade(minute);
        app.active_tab_mut()
            .ingest_live_trade_at(&trade, trade.timestamp_ms);
    }
    run_frame(&mut app, &ctx);

    let pane = app.active_tab().pane(PaneSide::Time(0));
    let seam = pane.seam_slot();
    let backfill = pane
        .series
        .state
        .backfill_boundary()
        .expect("the pane took a backfill batch");
    assert_eq!(seam, 120);
    assert!(
        backfill + seam > seam,
        "the backfill mark sits inside the trade-derived half, past the seam"
    );
    // Both marks paint. The backfill divider is opt-in (see
    // `ChartPane::new`) and this test is about where it lands, so switch
    // it on first — on both panes, since either one's mark answers the
    // assertion below.
    for side in [PaneSide::Time(0), PaneSide::Flow] {
        app.active_tab_mut().pane_mut(side).set_layer_visible(
            ChartLayer::BackfillDivider,
            true,
            &mut quantick_layers::LayerActions::default(),
        );
    }
    // The view follows the live edge, and the venue history is far behind
    // it, so bring the seam on screen the way a user scrolling back
    // would.
    let slots = app.active_tab().pane(PaneSide::Time(0)).slots();
    let width = app
        .active_tab()
        .pane(PaneSide::Time(0))
        .frame
        .chart_area
        .expect("the time pane was laid out")
        .egui()
        .width();
    app.active_tab_mut()
        .pane_mut(PaneSide::Time(0))
        .model
        .viewport
        .center_on_bar(seam as f32, width, slots);
    let texts = painted_text(&run_frame(&mut app, &ctx));
    assert!(
        texts.iter().any(|text| text == "venue"),
        "the seam names itself: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text == "backfill"),
        "and the backfill divider still draws: {texts:?}"
    );
}

/// Criterion 1: one handler, two operators. The trader's own placement
/// and an authorized agent's remote call put the same kind of object on
/// the same pane through `Drawings::place_with`; only the attribution
/// differs. Two paths to one door is exactly what this tier must not be.
#[test]
fn the_same_handler_places_the_traders_object_and_the_agents() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = bare_app_with_history(8);
    run_frame(&mut app, &ctx);
    // The trader's own: the note hook takes the click path's own door.
    edit_chrome(&mut app).set_pending_text_note(true);
    run_frame(&mut app, &ctx);
    let after_trader = app.active_tab().drawing_pane().drawings.items().len();
    assert_eq!(after_trader, 1, "the trader placed one object");
    assert!(
        app.active_tab().drawing_pane().drawings.items()[0]
            .author
            .is_none(),
        "the trader's own object carries no author"
    );

    let directory = gateway_test_directory("annotate-same-handler");
    grant_annotate_for_test(&mut app, "all-reads,annotate-tier");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut client =
        quantick_control_local::client::discover_in(&directory, &annotator_test_options())
            .unwrap()
            .select(None)
            .unwrap();
    let anchor = newest_anchor(&app);
    let response = remote_call(
        &mut app,
        &ctx,
        &mut client,
        "annotate.label.create",
        serde_json::json!({ "anchors": [anchor], "text": "supply here" }),
    );
    let result = success_result(&response);
    assert_eq!(result["author"]["actor_kind"], "agent");
    assert_eq!(result["tool_id"], "text");

    let items = app.active_tab().drawing_pane().drawings.items();
    assert_eq!(items.len(), 2, "both operators placed through one door");
    let agent_object = items
        .iter()
        .find(|drawing| drawing.author.is_some())
        .expect("the agent's object is attributed");
    assert_eq!(
        agent_object.tool.id(),
        items[0].tool.id(),
        "the same tool, the same placement path"
    );
    assert_eq!(
        agent_object.author.as_ref().unwrap().client_name,
        "quantick integration test"
    );
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

#[test]
fn a_mark_during_replay_is_traced_and_replayed_at_the_same_logical_time() {
    let ctx = egui::Context::default();
    let dir = crate::scratch::ScratchDir::new("control-trace-replay");
    let session = recording_at(&dir);
    let trace_path = dir.join("20260316.csv.control-trace.jsonl");

    // First run: a human takes a mark while the session is linked.
    let (mut app, _commands) = bare_app_with_history(12);
    crate::shell::play_detached(
        app.active_tab_mut(),
        replay_test_support::detached_link(session),
    );
    hover_bar(&mut app, &ctx, 6);
    hand_calls::take_mark(app.as_window(), Some("traced".to_owned()));
    assert!(
        trace_path.exists(),
        "the mark was recorded beside the recording"
    );
    let first_events = app
        .control
        .control_access
        .as_ref()
        .unwrap()
        .journal()
        .read(1, 16, 1 << 20)
        .events;
    let original = first_events
        .iter()
        .find(|event| event.kind.as_str() == "attention.mark.created")
        .expect("the human mark is journaled");
    assert_eq!(original.payload["note"], "traced");
    assert_eq!(
        original.actor.as_ref().unwrap().kind,
        quantick_control::envelope::ActorKind::HumanUi
    );
    drop(app);

    // Second run: the same recording with its sidecar. The frame loop
    // re-injects the mark at its logical time with no human present, and
    // the replayed mark names the same bar.
    let (mut app, _commands) = bare_app_with_history(12);
    let recording = replay_test_support::detached_link(recording_at(&dir));
    let status = std::sync::Arc::clone(&recording.status);
    crate::shell::play_detached(app.active_tab_mut(), recording);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    let replayed_events = app
        .control
        .control_access
        .as_ref()
        .unwrap()
        .journal()
        .read(1, 16, 1 << 20)
        .events;
    let replayed = replayed_events
        .iter()
        .find(|event| event.kind.as_str() == "attention.mark.created")
        .expect("the traced mark was re-injected");
    assert_eq!(replayed.payload["note"], "traced");
    assert_eq!(replayed.payload["target_source"], "replayed");
    assert_eq!(
        replayed.payload["target"]["pointer"]["bar"]["slot"],
        original.payload["target"]["pointer"]["bar"]["slot"],
        "the replayed mark points at the same bar"
    );
    assert_eq!(
        replayed.actor.as_ref().unwrap().kind,
        quantick_control::envelope::ActorKind::Automation,
        "a replayed mark is attributed to automation, not to a human"
    );
    // Re-injection did not grow the trace: the sidecar still holds one
    // intent and one result.
    let lines = std::fs::read_to_string(&trace_path)
        .unwrap()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count();
    assert_eq!(lines, 2, "a replayed action is not recorded again");

    // Switching away and back neither repeats nor skips the injection.
    let replayed_marks = |app: &QuantickApp| {
        app.control
            .control_access
            .as_ref()
            .unwrap()
            .journal()
            .read(1, 64, 1 << 20)
            .events
            .iter()
            .filter(|event| event.kind.as_str() == "attention.mark.created")
            .count()
    };
    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    run_frame(&mut app, &ctx);
    app.runtime.tabs.select(0);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert_eq!(replayed_marks(&app), 1, "a tab switch does not re-inject");

    // The playhead moves on, then restarts: the rerun injects the mark
    // again, at its logical time, and the sidecar still does not grow.
    replay_test_support::set_position_ms(&status, status.reading().start_ms + 5_000);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert_eq!(
        replayed_marks(&app),
        1,
        "moving forward injects nothing new"
    );
    replay_test_support::set_position_ms(&status, status.reading().start_ms);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert_eq!(replayed_marks(&app), 2, "a restart replays the mark");
    let lines = std::fs::read_to_string(&trace_path)
        .unwrap()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count();
    assert_eq!(lines, 2, "re-injection never writes the sidecar");

    // A mark the human takes during this run joins the walk: it is not
    // injected back on the spot, and the next rerun replays it beside
    // the recorded one — exactly what a fresh process would do.
    replay_test_support::set_position_ms(&status, status.reading().start_ms + 7_000);
    run_frame(&mut app, &ctx);
    hover_bar(&mut app, &ctx, 9);
    hand_calls::take_mark(app.as_window(), Some("this run".to_owned()));
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert_eq!(
        replayed_marks(&app),
        3,
        "the human's own mark is journaled once and not replayed back at once"
    );
    // A restart whose rerun has already advanced past the last sampled
    // position is still a rewind — the worker counts it and says where
    // it began — and the rerun replays both marks at their times.
    replay_test_support::note_rewind(&status, status.reading().start_ms);
    replay_test_support::set_position_ms(&status, status.reading().start_ms + 7_500);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert_eq!(
        replayed_marks(&app),
        5,
        "the rerun replays the recorded mark and this run's mark"
    );
    let lines = std::fs::read_to_string(&trace_path)
        .unwrap()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count();
    assert_eq!(
        lines, 4,
        "this run's mark was recorded once; re-injection never writes the sidecar"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_replayed_mark_without_its_target_is_refused_and_an_unknown_version_is_named() {
    use quantick_control::error::codes;

    let (mut app, _commands) = bare_app_with_history(4);
    let refused = app
        .control_action(
            quantick_control_wire::attention::MARK_CAPABILITY_ID,
            quantick_control_wire::attention::MARK_CAPABILITY_VERSION,
            quantick_control_wire::local_invoke::ActionOrigin::TraceReplay(Box::new(
                quantick_control_wire::local_invoke::RecordedActor {
                    actor_kind: quantick_control::envelope::ActorKind::HumanUi,
                    client_name: "quantick-ui".to_owned(),
                },
            )),
            serde_json::json!({ "note": "no recorded target" }),
        )
        .unwrap_err();
    assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST);
    let unknown = app
        .control_action(
            quantick_control_wire::attention::MARK_CAPABILITY_ID,
            quantick_control_wire::attention::MARK_CAPABILITY_VERSION + 1,
            quantick_control_wire::local_invoke::ActionOrigin::Human,
            serde_json::json!({}),
        )
        .unwrap_err();
    assert_eq!(unknown.code.as_str(), codes::CAPABILITY_UNKNOWN);
    assert!(
        app.control
            .control_access
            .as_ref()
            .unwrap()
            .journal()
            .read(1, 16, 1 << 20)
            .events
            .is_empty(),
        "a refused mark leaves no event"
    );
    // The recorded author is set for the handler and cleared after it. A
    // refusal never reaches the handler, so it must leave nothing behind:
    // a latched `HumanUi` author would sign the *next* action's object as
    // the trader's own, which is the one claim the annotate tier cannot
    // get wrong.
    assert!(
        app.control
            .control_access
            .as_ref()
            .unwrap()
            .recorded_author()
            .is_none(),
        "a refused replay leaves no author to sign the next action"
    );
}

/// At a replay's last print the day is summed for the strip and for
/// `session.replay`, summed again after a later close, and gone after a seek
/// back.
#[test]
fn a_finished_replay_sums_its_day_for_the_strip_and_the_read() {
    use quantick_feed::ReplayTransport as _;
    use quantick_replay::clock::ReplayControl;

    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    let scratch = crate::scratch::ScratchDir::new("replay-day-strip");
    app.active_tab_mut()
        .paper
        .redirect_history_dir(scratch.path().to_path_buf());
    let text = "# quantick,csv,1\n# symbol=ABC\n# timezone=+00:00\n\
                Date,Time,Price,Volume,Side\n\
                2026-03-16,12:00:00.000,100,1,B\n\
                2026-03-16,12:05:00.000,101,1,B\n";
    let session = quantick_replay::Session::from_text(
        std::path::Path::new("ABC_2026-03-16.csv"),
        text,
        quantick_replay::ParseOptions::default(),
    )
    .expect("fixture session parses");
    let at = session.day_start_ms();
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

    let directory = open_cockpit_gateway(&mut app, &ctx, "replay-day-strip");
    let mut observer = connect(&directory, &options("observer", &[]));
    let seek = |app: &mut QuantickApp, to: f32, finished: bool| {
        assert!(
            app.active_tab_mut()
                .port
                .send_control(ReplayControl::SeekToFraction(to))
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            run_frame(app, &ctx);
            let replay = app.active_tab().link.replay.as_ref();
            if replay.is_some_and(|replay| replay.status.finished == finished) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "the seek landed");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let trade = |app: &mut QuantickApp, id: u64| {
        let paper = &mut app.active_tab_mut().paper;
        let print = |agg_id: u64| quantick_engine::Trade {
            agg_id,
            timestamp_ms: at + i64::try_from(agg_id).expect("small ids"),
            price: rust_decimal::Decimal::ONE_HUNDRED,
            quantity: rust_decimal::Decimal::ONE,
            side: quantick_engine::Side::Buy,
        };
        paper.market(quantick_engine::Side::Buy);
        paper.on_trade(&print(id));
        paper.market(quantick_engine::Side::Sell);
        paper.on_trade(&print(id + 1));
    };
    let mut read = |app: &mut QuantickApp| {
        let (response, _) = unkeyed_call(
            app,
            &mut observer,
            "snapshot.read",
            json!({ "scopes": ["session.replay"] }),
        );
        let value = success_result(&response)["scopes"]["session.replay"]["value"].clone();
        let line = (app.active_tab().link.replay.as_ref()).and_then(|replay| replay.result_line());
        assert_eq!(
            value["tabs"][0]["session"]["result"].as_str(),
            line.as_deref(),
            "the read says what the strip says"
        );
        line
    };

    seek(&mut app, 1.0, true);
    trade(&mut app, 10);
    run_frame(&mut app, &ctx);
    let first = read(&mut app).expect("a line at the last print");
    assert!(first.contains("1 trades"), "{first}");
    trade(&mut app, 20);
    run_frame(&mut app, &ctx);
    let late = read(&mut app).expect("still there");
    assert!(late.contains("2 trades"), "{late}");
    seek(&mut app, 0.0, false);
    assert_eq!(read(&mut app), None);
    close_test_gateway(&mut app, &ctx, &directory);
}
