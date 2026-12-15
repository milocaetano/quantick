mod pane_model_tests;

use super::*;
use quantick_feed::replay::test_support as replay_test_support;

/// One client on the test gateway in `directory`, connected under `options`.
fn gateway_client(
    directory: &std::path::Path,
    options: &quantick_control_local::client::ConnectOptions,
) -> quantick_control_local::client::LocalClient {
    quantick_control_local::client::discover_in(directory, options)
        .unwrap()
        .select(None)
        .unwrap()
}

/// The gateway opened for an evidence test: the evidence tier granted (with
/// the screenshot scope when `screenshot`), and one evidence client on it.
fn evidence_gateway(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    name: &str,
    screenshot: bool,
    queue_capacity: usize,
) -> (
    std::path::PathBuf,
    quantick_control_local::client::LocalClient,
) {
    let directory = gateway_test_directory(&format!("evidence-{name}"));
    let grant = if screenshot {
        "all-reads,observe.evidence,observe.screenshot"
    } else {
        "all-reads,observe.evidence"
    };
    grant_annotate_for_test(app, grant);
    enable_test_gateway(app, ctx, &directory, queue_capacity);
    let client = gateway_client(&directory, &evidence_test_options());
    (directory, client)
}

#[test]
fn collapsed_context_canvases_are_hidden_in_both_scene_and_workspace() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(40);
    run_frame(&mut app, &ctx);
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    app.active_tab_mut().canvas.fold(false, true);
    run_frame(&mut app, &ctx);

    let context_ids = app
        .active_tab()
        .time_panes
        .iter()
        .map(|pane| pane.id)
        .collect::<Vec<_>>();
    let mut registry = crate::control::standard_registry().unwrap();
    let scopes = [
        observer_scope("scene.controls"),
        observer_scope("workspace.summary"),
    ];
    let capture = registry
        .capture(&app, &observer_instance(), &scopes)
        .unwrap()
        .into_serialized()
        .unwrap();
    let scene = &capture.scopes[&scopes[0]].value;
    let workspace = &capture.scopes[&scopes[1]].value;

    for pane_id in context_ids {
        assert!(
            !scene_control_ids(scene).contains(&format!("pane.{pane_id}.canvas")),
            "a collapsed context canvas was reported as visible"
        );
    }
    assert_eq!(workspace["tabs"][0]["context_collapsed"], true);
    let visible = workspace["tabs"][0]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|pane| pane["visible"] == true)
        .count();
    assert_eq!(visible, 1, "only the flow canvas remains visible");
}

#[test]
fn folded_flow_and_upper_context_have_no_stale_geometry_or_scene_canvases() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(40);
    run_frame(&mut app, &ctx);
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    let tab = app.active_tab();
    assert!(tab.flow_pane.frame.chart_area.is_some());
    assert!(tab.time_panes[0].frame.chart_area.is_some());
    let hidden_ids = [tab.flow_pane.id, tab.time_panes[0].id];
    let visible_id = tab.time_panes[1].id;

    let tab = app.active_tab_mut();
    tab.canvas
        .restore_context_heights(&[0.4, 0.6], &[true, false]);
    tab.canvas.fold(true, true);
    run_frame(&mut app, &ctx);

    let tab = app.active_tab();
    assert_eq!(tab.focused_side(), PaneSide::Time(1));
    for pane in [&tab.flow_pane, &tab.time_panes[0]] {
        assert!(pane.frame.chart_area.is_none());
        assert!(pane.frame.plot_area.is_none());
        assert!(pane.frame.price_gutter.is_none());
        let viewport = crate::control::chart::viewport_snapshot(pane);
        assert!(!viewport.geometry_available);
        assert_eq!(viewport.visible_start_slot.0, 0);
        assert_eq!(viewport.visible_end_slot_exclusive.0, 0);
        assert!(viewport.price_range.is_none());
    }
    assert!(tab.time_panes[1].frame.chart_area.is_some());
    let scene = observer_scene(&app);
    let ids = scene_control_ids(&scene);
    for id in hidden_ids {
        assert!(!ids.contains(&format!("pane.{id}.canvas")));
    }
    assert!(ids.contains(&format!("pane.{visible_id}.canvas")));
}

/// An operator sees what the trader sees: the corner is named in the
/// scene, with the rectangle it was drawn at, and the popup's two controls
/// name the capabilities that operate them.
#[test]
fn the_scene_names_the_corner_and_what_operates_it() {
    let (mut app, _notices, _channels) = test_app_with_notices();
    let ctx = egui::Context::default();
    app.active_tab_mut().link.forced_stall = Some(quantick_sources::stall::ForcedStall::Silent);
    run_frame(&mut app, &ctx);

    let scene = observer_scene(&app);
    let chip = scene["controls"]
        .as_array()
        .expect("the scene reports a control list")
        .iter()
        .find(|control| control["control_id"] == "feed_status.chip")
        .expect("the corner is on screen, so the scene names it")
        .clone();
    assert_eq!(chip["label"], "quiet", "the word the status bar paints");
    assert_eq!(chip["role"], "toggle");
    assert_eq!(chip["selected"], false, "the popup is shut");
    assert!(
        chip["bounds"].is_object(),
        "the one control with no capability behind it has to be reachable by its rectangle"
    );
    assert!(
        !scene_control_ids(&scene)
            .iter()
            .any(|id| id == "feed_status.reconnect"),
        "a control behind a click is not on screen"
    );

    let chip_rect = app
        .chrome_reads()
        .feed_drawn()
        .chip
        .expect("the corner is up");
    click_chart(&mut app, &ctx, chip_rect.center());
    let scene = observer_scene(&app);
    let calls: Vec<String> = scene["controls"]
        .as_array()
        .expect("the scene reports a control list")
        .iter()
        .filter(|control| {
            control["control_id"]
                .as_str()
                .is_some_and(|id| id.starts_with("feed_status."))
        })
        .filter_map(|control| control["capability_id"].as_str().map(str::to_owned))
        .collect();
    // A connected feed gone silent leads with Reload: the popup fills and
    // paints it first, and the scene lists it first.
    assert_eq!(calls, ["feed.reload", "feed.reconnect"]);
}

/// The scripted click lands on the canvas of the pane it names, and asks
/// for nothing that is not on screen: no draw yet means no geometry, and a
/// canvas with no tape has no tape menu to open.
#[test]
fn the_scripted_click_lands_on_the_pane_it_names() {
    let (mut app, _events, _commands, _book) = test_app();
    assert_eq!(
        context_menu_point(ContextMenuPane::Tape, &app.active_tab().flow_pane),
        None,
        "nothing has drawn yet, so there is no geometry to click"
    );

    let rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1000.0, 400.0));
    {
        let pane = &mut app.active_tab_mut().flow_pane;
        pane.frame.chart_rect = Some(crate::scene_painter::pixel_rect(rect));
        pane.frame.lane_divider_x = Some(700.0);
    }
    let tape = context_menu_point(ContextMenuPane::Tape, &app.active_tab().flow_pane)
        .expect("a drawn tape can be clicked");
    assert!(tape.x > 700.0 && tape.x < 1000.0, "{tape:?}");
    let chart = context_menu_point(ContextMenuPane::Chart, &app.active_tab().flow_pane)
        .expect("and so can the candles");
    assert!(chart.x > 0.0 && chart.x < 700.0, "{chart:?}");
    assert!(rect.contains(tape) && rect.contains(chart));

    // No lane: the candles still answer, the tape has nothing to open.
    app.active_tab_mut().flow_pane.frame.lane_divider_x = None;
    assert_eq!(
        context_menu_point(ContextMenuPane::Tape, &app.active_tab().flow_pane),
        None
    );
    assert!(context_menu_point(ContextMenuPane::Chart, &app.active_tab().flow_pane).is_some());
}

/// With a recording playing and the round trips closed, the scripted
/// seek presses Restart once — and only once, whatever the next frame
/// finds.
#[test]
fn the_scripted_replay_restart_seeks_once_the_trades_are_in() {
    let (mut app, evt_tx, mut cmd_rx, _book_tx) = test_app();
    let dir = crate::scratch::ScratchDir::new("replay-restart-hook");
    let journal = dir.join("journal");
    app.active_tab_mut().paper.redirect_history_dir(journal);
    crate::shell::play_detached(
        app.active_tab_mut(),
        replay_test_support::detached_link(recording_at(&dir)),
    );
    while cmd_rx.try_recv().is_ok() {}
    app.chrome.harness.arm_replay_restart(1);

    // No round trip yet: the hook waits rather than seeking an empty
    // ledger, which would photograph nothing it exists to show.
    app.chrome
        .harness
        .apply_replay_restart(&mut app.runtime.tabs, &app.config);
    assert_eq!(
        app.chrome.harness.replay_restart_after(),
        Some(1),
        "the seek fired before a trade had closed"
    );

    // One round trip, then the seek.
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
    assert_eq!(app.active_tab().paper.session_trades().len(), 1);

    app.chrome
        .harness
        .apply_replay_restart(&mut app.runtime.tabs, &app.config);
    assert_eq!(
        app.chrome.harness.replay_restart_after(),
        None,
        "the hook is consumed"
    );
    assert!(
        matches!(
            cmd_rx.try_recv(),
            Ok(FeedCommand::Replay(ReplayControl::Restart))
        ),
        "the transport was asked for its own Restart"
    );

    // A second frame asks for nothing: an env var is a request for this
    // run, not a standing rule.
    app.chrome
        .harness
        .apply_replay_restart(&mut app.runtime.tabs, &app.config);
    assert!(cmd_rx.try_recv().is_err(), "the seek repeated itself");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The scripted seek needs a recording under it: on a live feed there is
/// no timeline to restart, so the hook waits instead of firing into one
/// — and the transport channel stays empty.
#[test]
fn the_scripted_replay_restart_waits_for_a_recording() {
    let (mut app, _evt_tx, mut cmd_rx, _book_tx) = test_app();
    // Whatever the startup already asked the feed for is not the
    // subject; only what the hook adds after it is.
    while cmd_rx.try_recv().is_ok() {}
    app.chrome.harness.arm_replay_restart(1);
    app.chrome
        .harness
        .apply_replay_restart(&mut app.runtime.tabs, &app.config);
    assert_eq!(
        app.chrome.harness.replay_restart_after(),
        Some(1),
        "a live feed has no timeline to seek"
    );
    assert!(
        cmd_rx.try_recv().is_err(),
        "and nothing was asked of the transport"
    );
}

#[test]
fn a_selected_drawing_exposes_its_edit_and_delete_controls() {
    let mut h = app_harness(app_with_history(200).0, TEST_WINDOW);
    arm_drawing_from_toolbox(&mut h, "rectangle");
    drag_on(&mut h, egui::pos2(620.0, 300.0), egui::pos2(800.0, 450.0));
    assert_eq!(h.state().active_tab().flow_pane.drawings.items().len(), 1);
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.selected(),
        Some(0)
    );

    open_inspector(&mut h);
    let output = frame(&mut h);
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.selected(),
        Some(0)
    );
    let texts = painted_text(&output);
    for label in [
        "Rectangle settings",
        "Style",
        "line width (px)",
        "fill opacity",
        "Delete drawing",
    ] {
        assert!(
            texts.iter().any(|text| text.contains(label)),
            "selected drawing inspector omitted {label:?}; painted text: {texts:?}"
        );
    }
}

/// A tape-only right pane has no candles to pan: the same launch hooks must
/// exercise the visible context candles without moving the tape's own view.
#[test]
fn the_scripted_view_targets_visible_tick_candles_beside_an_independent_tape() {
    let (mut app, _commands) = app_with_history(400);
    let ctx = egui::Context::default();
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    app.active_tab_mut().time_panes[0]
        .spec
        .update(
            quantick_engine::bar_selection::SelectionCommand::Replace(
                crate::state::BarSpec::Tick(2).into(),
            ),
            quantick_engine::bar_selection::BarInputAvailability::PRINTS,
        )
        .unwrap();
    app.active_tab_mut().apply_spec_changes();
    app.active_tab_mut().apply_spec_changes();
    for layer in [ChartLayer::TapeChart, ChartLayer::TapeOnly] {
        app.active_tab_mut()
            .flow_pane
            .set_layer_visible(layer, true, &mut Default::default());
    }
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert!(app.active_tab().shows_context_charts());
    assert_eq!(
        app.active_tab().time_panes[0].series.state.spec(),
        &crate::state::BarSpec::Tick(2)
    );
    assert!(app.active_tab().tape().cached_config().tape_only());
    assert!(app.active_tab().time_panes[0].slots() > 0);
    let flow_before = crate::control::chart::viewport_snapshot(&app.active_tab().flow_pane);
    let candles_before = crate::control::chart::viewport_snapshot(&app.active_tab().time_panes[0]);
    let tape_before = app.active_tab().tape().cached_config().clone();

    app.chrome.harness.arm_candle_width(40.0);
    app.chrome.harness.arm_pan_px(-160.0);
    app.chrome
        .harness
        .apply_scripted_view(&mut app.runtime.tabs);

    let candles_after = crate::control::chart::viewport_snapshot(&app.active_tab().time_panes[0]);
    assert_eq!(candles_after.pixels_per_bar.as_str(), "40");
    assert!(!candles_after.follows_live);
    assert_ne!(candles_after.right_edge_bar, candles_before.right_edge_bar);
    assert_eq!(
        crate::control::chart::viewport_snapshot(&app.active_tab().flow_pane),
        flow_before,
        "candle hooks cannot alter the right tape viewport"
    );
    assert_eq!(app.active_tab().tape().cached_config(), &tape_before);
}

/// What the window is showing is what the file records — the arrangement
/// is read off the live state at save time, so nothing can be arranged
/// through a path that forgot to mark it.
#[test]
fn the_saved_workspace_describes_the_window_that_saved_it() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("capture"));
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    app.active_tab_mut().canvas.split_fraction = 0.35;
    app.active_tab_mut().focus = PaneSide::Flow;
    app.runtime.tz = TzOffset::new(-180);
    app.surfaces.dock.open_tab(DockTab::Trading);
    app.surfaces.toolrail.set_dock(ToolboxDock::Bottom);
    app.health.show_perf = false;

    let workspace = app.workspace_state().capture_workspace();

    assert_eq!(workspace.tabs.len(), 1);
    let tab = &workspace.tabs[0];
    assert_eq!(tab.layout, crate::config::DeclaredLayout::TimeAndFlow);
    assert_eq!(tab.split_fraction, Some(0.35));
    assert_eq!(tab.focus, Some(ui_state::SavedFocus::Flow));
    assert_eq!(
        tab.flow_bars,
        app.active_tab()
            .flow_pane
            .series
            .state
            .spec()
            .to_config_string(),
        "the recorded rule is the one the pane is actually on"
    );
    assert!(
        tab.time_bars.is_some(),
        "a tab showing the split records the interval its time pane is on"
    );
    let chrome = workspace.chrome.expect("the chrome is part of a workspace");
    assert_eq!(chrome.timezone_minutes, -180);
    assert_eq!(chrome.dock_tab, Some(ui_state::SavedDockTab::Trading));
    assert_eq!(chrome.rail_dock, ui_state::SavedRailDock::Bottom);
    assert!(!chrome.perf_readings);
}

/// Let the flow pane's order-flow worker publish everything it was sent, and
/// run the frame that adopts it, until one such round changes nothing the
/// chart projection reads from the pane. The frame can hand the worker new
/// input (a price grid, a projection request), so one round is not always
/// enough; a bounded number is.
fn settle_flow_pane(app: &mut QuantickApp, ctx: &egui::Context) {
    let observed = |app: &QuantickApp| {
        let pane = &app.active_tab().flow_pane;
        (
            pane.series.state.timeline_revision(),
            crate::control::chart::viewport_snapshot(pane),
        )
    };
    for _ in 0..8 {
        let before = observed(app);
        app.active_tab_mut().tape_mut().flush_for_test();
        run_frame(app, ctx);
        if observed(app) == before {
            return;
        }
    }
    panic!("the flow pane kept changing after eight worker flushes and frames");
}

#[test]
fn gateway_client_reads_the_running_application() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(12);
    let directory = gateway_test_directory("read");
    let _descriptor_path = enable_test_gateway(&mut app, &ctx, &directory, 8);
    // The observer-read claim below compares two reads, so nothing but those
    // reads may move the chart between them. The order-flow worker is still
    // publishing what the backfill sent it, and the frame that adopts its
    // capture bucket refolds the footprints, which moves the chart's timeline
    // revision (#408).
    settle_flow_pane(&mut app, &ctx);
    let discovery =
        quantick_control_local::client::discover_in(&directory, &gateway_test_options()).unwrap();
    assert!(discovery.issues.is_empty());
    let mut client = discovery.select(None).unwrap();
    assert!(
        client
            .effective_scopes()
            .contains(&quantick_control::id::PermissionId::new("observe.chart").unwrap())
    );

    let request_id = client
        .send(
            crate::control::SNAPSHOT_CAPABILITY_ID,
            serde_json::json!({
                "scopes": ["system.info", "workspace.summary", "chart.summary"]
            }),
        )
        .unwrap();
    wait_for_queued_gateway_requests(&app, 1);
    // Application frames drain the queue; the socket thread never does. Under
    // a 250-microsecond per-frame budget a loaded machine can need more than
    // one frame, which is the budget working, not the drain failing.
    drain_gateway_requests(&mut app, &ctx);
    let response = client.read().unwrap();
    assert_eq!(response.request_id, request_id);
    let first_revisions = response.module_revisions.clone();
    let result = match response.outcome {
        quantick_control::wire::ResponseOutcome::Success { result } => result,
        quantick_control::wire::ResponseOutcome::Failure { error } => {
            panic!("running-app read failed: {error:?}")
        }
    };
    assert_eq!(
        result["scopes"]["chart.summary"]["value"]["panes"][0]["closed_bar_count"],
        "12"
    );
    assert_eq!(
        result["scopes"]["workspace.summary"]["value"]["tabs"][0]["symbol"],
        "TESTUSDT"
    );

    // An observer read changes nothing: the same scopes read again report
    // the same module revisions (threat model O-08).
    let again = client
        .send(
            crate::control::SNAPSHOT_CAPABILITY_ID,
            serde_json::json!({
                "scopes": ["system.info", "workspace.summary", "chart.summary"]
            }),
        )
        .unwrap();
    wait_for_queued_gateway_requests(&app, 1);
    drain_gateway_requests(&mut app, &ctx);
    let repeated = client.read().unwrap();
    assert_eq!(repeated.request_id, again);
    assert_eq!(
        repeated.module_revisions, first_revisions,
        "observer reads leave every module revision where it was"
    );

    close_test_gateway(&mut app, &ctx, &directory);
}

#[test]
fn observer_modules_project_headless_state_that_matches_their_schemas() {
    let (app, _commands) = app_with_history(12);
    let mut registry = crate::control::standard_registry().unwrap();
    let descriptors = registry
        .descriptors()
        .map(|descriptor| (descriptor.scope_id.clone(), descriptor.schema.clone()))
        .collect::<Vec<_>>();
    let scopes = descriptors
        .iter()
        .map(|(scope_id, _)| scope_id.clone())
        .collect::<Vec<_>>();

    let capture = registry
        .capture(&app, &observer_instance(), &scopes)
        .unwrap()
        .into_serialized()
        .unwrap();
    assert!(capture.omitted_scopes.is_empty());
    assert_eq!(
        capture.scopes.len(),
        descriptors.len(),
        "every registered scope is projected"
    );
    for (scope_id, schema) in descriptors {
        let value = &capture
            .scopes
            .get(&scope_id)
            .unwrap_or_else(|| panic!("{scope_id} was projected"))
            .value;
        quantick_control::schema::validate_instance(&schema, value)
            .unwrap_or_else(|error| panic!("{scope_id} instance is invalid: {error}"));
    }

    let chart = &capture.scopes[&observer_scope("chart.summary")].value;
    assert_eq!(chart["panes"][0]["closed_bar_count"], "12");
    assert_eq!(chart["panes"][0]["symbol"], "TESTUSDT");
    assert_eq!(chart["panes"][0]["viewport"]["geometry_available"], false);
    assert_eq!(chart["panes"][0]["viewport"]["visible_start_slot"], "0");
    assert_eq!(
        chart["panes"][0]["viewport"]["visible_end_slot_exclusive"],
        "0"
    );
    let feed = &capture.scopes[&observer_scope("feed.status")].value;
    assert_eq!(feed["tabs"][0]["history_trade_count"], "12");
    assert_eq!(
        feed["tabs"][0]["provenance"]["price"],
        "venue_or_broker_trade"
    );
}

/// Criterion 2 of roadmap 5.1, for the nine new scopes: a split chart
/// captures both panes, keeps them apart, and keeps the focus and the
/// provenance the trader can see on screen.
#[test]
fn observer_new_scopes_preserve_two_pane_focus_and_provenance() {
    let (mut h, _commands) = split_harness(80);
    let time_point = pane_point(h.state(), PaneSide::Time(0));
    click_at(&mut h, time_point);
    assert_eq!(h.state().active_tab().focused_side(), PaneSide::Time(0));

    let mut registry = crate::control::standard_registry().unwrap();
    let scopes = [
        observer_scope("analysis.indicators"),
        observer_scope("analysis.drawings"),
        observer_scope("orderflow.footprint"),
        observer_scope("session.paper"),
        observer_scope("workspace.summary"),
        observer_scope("chart.summary"),
    ];
    let capture = registry
        .capture(h.state(), &observer_instance(), &scopes)
        .unwrap()
        .into_serialized()
        .unwrap();

    // The three pane-addressed scopes see both panes, and tell them apart
    // by id and by side rather than by position.
    let flow_id = h.state().active_tab().pane(PaneSide::Flow).id.to_string();
    let time_id = (h.state().active_tab().pane(PaneSide::Time(0)).id).to_string();
    for scope in [&scopes[0], &scopes[1], &scopes[2]] {
        let panes = capture.scopes[scope].value["tabs"][0]["panes"]
            .as_array()
            .unwrap_or_else(|| panic!("{scope} publishes a pane list"));
        assert_eq!(panes.len(), 2, "{scope} captures both panes of a split");
        let sides = panes
            .iter()
            .map(|pane| pane["side"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert!(
            sides.contains(&"flow") && sides.contains(&"time"),
            "{scope} names each pane's side; got {sides:?}"
        );
        let ids = panes
            .iter()
            .map(|pane| pane["pane_id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        assert!(
            ids.contains(&flow_id) && ids.contains(&time_id),
            "{scope} addresses panes by the ids the rest of the capture uses"
        );
    }

    // The focus itself stays where the interaction scope reports it: the
    // new scopes address panes, they do not re-answer which one is focused,
    // so the two can never disagree.
    let focus = registry
        .capture(
            h.state(),
            &observer_instance(),
            std::slice::from_ref(&observer_scope("interaction.selection")),
        )
        .unwrap()
        .into_serialized()
        .unwrap();
    let selection = &focus.scopes[&observer_scope("interaction.selection")].value;
    assert_eq!(selection["focused_pane_side"], "time");
    assert_eq!(selection["focused_pane_id"], time_id);

    // Provenance survives the split: the paper ledger names its source once
    // per tab, not once per pane, because that is where it lives.
    let paper = &capture.scopes[&scopes[3]].value["tabs"][0];
    assert_eq!(paper["provenance"], "paper_trading_session_ledger");
    assert_eq!(paper["symbol"], "TESTUSDT");

    // The workspace and chart summaries agree: both panes visible, one
    // focused, each on the market the tab names.
    let workspace = &capture.scopes[&scopes[4]].value["tabs"][0];
    assert_eq!(workspace["layout"], "time_and_flow");
    assert_eq!(workspace["focused_pane"], "time");
    let visible = workspace["panes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|pane| pane["visible"] == true)
        .collect::<Vec<_>>();
    assert_eq!(visible.len(), 2);
    let focused = visible.iter().filter(|pane| pane["focused"] == true);
    assert_eq!(focused.count(), 1);
    let panes = capture.scopes[&scopes[5]].value["panes"]
        .as_array()
        .unwrap();
    assert_eq!(panes.len(), 2);
    assert!(panes.iter().all(|pane| pane["feed_id"] == "binance"));
    assert!(panes.iter().all(|pane| pane["symbol"] == "TESTUSDT"));
    let focused = panes.iter().filter(|pane| pane["focused"] == true);
    assert_eq!(focused.count(), 1);
}

/// Where a capture's time actually goes, scope by scope.
///
/// The whole-capture guard says whether the total fits; it cannot say what
/// to shrink when it does not. This times each registered scope on its own
/// over the same loaded workspace, so a budget decision is made against
/// measurements instead of a guess about which projection is expensive.
///
/// Reading only, so it is `#[ignore]`d: it asserts nothing, and the numbers
/// it prints are worth having on the record when a scope is added.
#[test]
#[ignore]
fn observer_per_scope_capture_cost() {
    const MEASURED: usize = 200;

    let (app, _commands) = loaded_observer_workspace(2_000);
    let mut registry = crate::control::standard_registry().unwrap();
    let scope_ids = registry
        .descriptors()
        .map(|descriptor| descriptor.scope_id.clone())
        .collect::<Vec<_>>();
    let instance = observer_instance();
    for scope in scope_ids {
        let one = [scope.clone()];
        for _ in 0..25 {
            drop(registry.capture(&app, &instance, &one).unwrap());
        }
        let mut elapsed = Vec::with_capacity(MEASURED);
        for _ in 0..MEASURED {
            drop(registry.capture(&app, &instance, &one).unwrap());
            elapsed.push(registry.performance().last_capture_us);
        }
        elapsed.sort_unstable();
        let median = elapsed[elapsed.len() / 2];
        let worst = *elapsed.last().unwrap();
        println!(
            "CONTROL_SCOPE_COST {{\"scope\":\"{scope}\",\"median_us\":{median},\"worst_us\":{worst}}}"
        );
    }
}

/// Heap work one coherent capture of every scope may do on the loaded
/// fixture. Readings: 1285 allocations, 67368 bytes on Windows, 67358 on Linux;
/// 1287 allocations, 80979 bytes on Windows once the layout's scopes and
/// `appearance.state` were merged together; 81179 on Windows with the tab
/// strip's three tokens, each semantic color adding about 67 bytes to the
/// capture; 1303 allocations, 83242 bytes on Windows once main's venue candles
/// (#786) were merged in; 1317 allocations, 86540 bytes on Windows with the
/// settings panels' fourteen `panel_*` tokens; Light's paper plates add three
/// more tokens, about 200 bytes. No Linux reading of that tree yet, and Linux
/// has read a few bytes apart before, so the byte ceiling sits about 3.5%
/// above the Windows reading: room for a few more tokens, not for a new
/// scope. 1349 allocations, 90028 bytes on Windows once each drawing row
/// named its layout and All windows (forty rows on the fixture). 1461
/// allocations, 94144 bytes on Windows once each closed trade carried its
/// `fees_points` and the report its gross / fees / net row (93632 without
/// the trade field); the byte ceiling sits about 3.5% above that again.
/// 1455 allocations, 97432 bytes on Windows once each chart pane carried its
/// `late_prints`; the byte ceiling keeps the same few hundred bytes of room.
const CORE_CAPTURE_MAX_ALLOCS: u64 = 1480;
const CORE_CAPTURE_MAX_ALLOC_BYTES: u64 = 97700;

#[test]
fn observer_core_capture_stays_within_the_ui_budget() {
    // The always-on guard counts the heap work the UI budget exists to
    // bound, so the result cannot depend on the host. Time stays with the
    // gateway's elapsed guard in production: a slowdown that allocates
    // nothing new does not fail this test.
    measure_core_capture_heap().assert_within(
        "core capture",
        CORE_CAPTURE_MAX_ALLOCS,
        CORE_CAPTURE_MAX_ALLOC_BYTES,
    );
}

#[test]
fn gateway_exit_shutdown_removes_discovery() {
    use quantick_control::error::codes;

    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(1);
    let directory = gateway_test_directory("exit");
    let descriptor_path = enable_test_gateway(&mut app, &ctx, &directory, 4);
    let descriptor: quantick_control::descriptor::InstanceDescriptor =
        serde_json::from_slice(&std::fs::read(&descriptor_path).unwrap()).unwrap();

    eframe::App::on_exit(&mut app, None);
    assert!(!descriptor_path.exists(), "exit removes discovery");
    assert!(
        app.control
            .control_access
            .as_ref()
            .expect("control access is installed")
            .is_disabled_for_test()
    );
    let error =
        quantick_control_local::client::LocalClient::connect(descriptor, &gateway_test_options())
            .unwrap_err();
    assert_eq!(error.code.as_str(), codes::INSTANCE_GONE);
    std::fs::remove_dir_all(directory).unwrap();
}

/// Heap work one capture of the largest allowed chart-window page may do.
/// Readings: 481 allocations, 7973 bytes, on Windows and Linux.
const MAX_CHART_WINDOW_CAPTURE_MAX_ALLOCS: u64 = 555;
const MAX_CHART_WINDOW_CAPTURE_MAX_ALLOC_BYTES: u64 = 9200;

#[test]
fn observer_max_chart_window_capture_stays_within_the_ui_budget() {
    // Counted heap work, for the reason the core capture guard gives.
    measure_max_chart_window_capture_heap().assert_within(
        "maximum chart-window capture",
        MAX_CHART_WINDOW_CAPTURE_MAX_ALLOCS,
        MAX_CHART_WINDOW_CAPTURE_MAX_ALLOC_BYTES,
    );
}

#[test]
fn observer_cursor_resolves_the_exact_bar_under_the_pointer() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(40);
    run_frame(&mut app, &ctx);
    let expected_slot = 20usize;
    let position = {
        let pane = &app.active_tab().flow_pane;
        let chart = pane
            .frame
            .chart_area
            .expect("the pane reported its rect")
            .egui();
        let right = pane.frame.candles_right.unwrap_or_else(|| chart.right());
        egui::pos2(
            pane.model
                .viewport
                .x_center(expected_slot, right, pane.slots()),
            chart.center().y,
        )
    };
    run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerMoved(position)]);

    let mut registry = crate::control::standard_registry().unwrap();
    let scope = observer_scope("interaction.cursor");
    let capture = registry
        .capture(&app, &observer_instance(), std::slice::from_ref(&scope))
        .unwrap()
        .into_serialized()
        .unwrap();
    let cursor = &capture.scopes[&scope].value;
    assert_eq!(cursor["pointer_availability"]["available"], true);
    assert_eq!(cursor["pointer"]["slot"], expected_slot.to_string());
    assert_eq!(cursor["pointer"]["bar"]["slot"], expected_slot.to_string());
    assert_eq!(cursor["pointer"]["bar"]["state"], "closed");
    assert_eq!(cursor["pointer"]["symbol"], "TESTUSDT");
}

#[test]
fn the_scene_names_the_same_controls_two_frames_running() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(20);
    run_frame(&mut app, &ctx);
    let first = observer_scene(&app);
    run_frame(&mut app, &ctx);
    let second = observer_scene(&app);
    assert_eq!(
        first, second,
        "a frame passing may not rename anything on screen"
    );

    // And the identifiers are not positions in disguise. Switching the
    // dock adds or removes a strip of tabs ahead of the chart canvases,
    // moving every control after it; one that answered to its index would
    // be renamed by that alone, and an assistant told to press it a moment
    // later would press whatever had slid into its place.
    let before = scene_control_ids(&first);
    let dock_was_open = app.surfaces.dock.visible();
    app.surfaces.dock.toggle_visible();
    run_frame(&mut app, &ctx);
    let after = scene_control_ids(&observer_scene(&app));
    let dock_now_listed = after.iter().any(|id| id.starts_with("dock."));
    assert_ne!(
        dock_now_listed, dock_was_open,
        "switching the dock changes what is on screen"
    );
    assert_ne!(
        after.len(),
        before.len(),
        "so the controls after it have all moved"
    );
    let survivors: Vec<&String> = before
        .iter()
        .filter(|id| id.starts_with("tool_rail.") || id.starts_with("toolbar."))
        .collect();
    assert!(
        !survivors.is_empty(),
        "the rail and the layer toggles are on screen in this fixture"
    );
    for id in survivors {
        assert!(
            after.contains(id),
            "{id} kept its place on screen and must keep its name"
        );
    }
}

#[test]
fn the_control_the_cursor_resolves_to_is_one_the_scene_names() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(40);
    run_frame(&mut app, &ctx);
    let position = {
        let pane = &app.active_tab().flow_pane;
        let chart = pane
            .frame
            .chart_area
            .expect("the pane reported its rect")
            .egui();
        chart.center()
    };
    run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerMoved(position)]);

    // One capture, so the two scopes cannot describe different moments.
    let mut registry = crate::control::standard_registry().unwrap();
    let scopes = [
        observer_scope("interaction.cursor"),
        observer_scope("scene.controls"),
    ];
    let capture = registry
        .capture(&app, &observer_instance(), &scopes)
        .unwrap()
        .into_serialized()
        .unwrap();
    let cursor = &capture.scopes[&scopes[0]].value;
    let scene = &capture.scopes[&scopes[1]].value;

    assert_eq!(cursor["semantic_scene"]["available"], true);
    assert_eq!(
        cursor["pointer"]["control_id_availability"]["available"],
        true
    );
    let under_pointer = cursor["pointer"]["control_id"]
        .as_str()
        .expect("the pointer resolves to a control");
    assert!(
        scene_control_ids(scene).contains(&under_pointer.to_owned()),
        "the cursor answered {under_pointer}, which the scene does not name"
    );

    // And it is the canvas of the pane the cursor reports, not merely some
    // control that happens to exist.
    let control = scene_control(scene, under_pointer);
    assert_eq!(control["role"], "canvas");
    assert_eq!(control["owner"]["kind"], "tab");
    assert_eq!(
        control["control_id"],
        format!(
            "pane.{}.canvas",
            cursor["pointer"]["pane_id"].as_str().unwrap()
        )
    );

    // A canvas is the one control the frame already measured, so it is the
    // one that answers with a rectangle instead of saying it has none.
    assert_eq!(control["bounds_availability"]["available"], true);
    assert!(control["bounds"]["width_pt"].is_string());
}

#[test]
fn observer_resolves_mirrored_drawings_without_leaking_user_text() {
    const CANARY: &str = "CANARY_PRIVATE_PATH_C:\\Users\\Trader\\secret";

    let (mut h, _commands) = split_harness(200);
    let slot = 100;
    let (time, price) = {
        let pane = &h.state().active_tab().flow_pane;
        let bar = pane.closed_bar(slot).expect("fixture bar");
        (
            pane.slot_open_time(slot).expect("fixture market time"),
            rust_decimal::prelude::ToPrimitive::to_f64(&bar.close).unwrap(),
        )
    };
    let flow = &mut h.state_mut().active_tab_mut().flow_pane;
    assert!(flow.drawings.place_with(
        drawing_tool("horizontal-line"),
        &drawings::DrawingBand::Price,
        ChartPoint::at_time(slot as f32 + 0.5, price, Some(time)),
        |tool| drawings::NewDrawing::explicit(
            drawings::DrawingStyle::default(),
            tool.default_payload()
        ),
    ));
    let selected = flow.drawings.selected().expect("placement selects");
    flow.drawings.rename_at(selected, CANARY);
    flow.drawings
        .selected_mut()
        .expect("selected drawing")
        .scope = DrawingScope::AllCharts;
    h.state_mut().active_tab_mut().link.notice = FeedNotice::attention(CANARY, CANARY);
    h.step();

    let time_chart = (h.state().active_tab().pane(PaneSide::Time(0)).frame)
        .chart_area
        .expect("time pane reported its rect")
        .egui();
    let position = egui::pos2(
        time_chart.center().x,
        price_y(h.state(), PaneSide::Time(0), price),
    );
    step_events(&mut h, vec![egui::Event::PointerMoved(position)]);

    let mut registry = crate::control::standard_registry().unwrap();
    let scopes = [
        observer_scope("feed.status"),
        observer_scope("interaction.cursor"),
        observer_scope("interaction.selection"),
    ];
    let capture = registry
        .capture(h.state(), &observer_instance(), &scopes)
        .unwrap()
        .into_serialized()
        .unwrap();
    let encoded = serde_json::to_string(&capture).unwrap();
    assert!(
        !encoded.contains(CANARY),
        "observer output redacts user text"
    );

    let notice = &capture.scopes[&scopes[0]].value["tabs"][0]["notice"];
    assert_eq!(notice["kind"], "attention");
    assert_eq!(notice["headline_present"], true);
    assert_eq!(notice["next_step_present"], true);
    assert_eq!(
        notice["text_availability"],
        "redacted_pending_attention_scope"
    );
    let drawing = &capture.scopes[&scopes[1]].value["pointer"]["drawing"];
    // Every chart of the market holds the mark itself: the hit is the time
    // chart's own copy, not a mirror of the flow chart's.
    assert_eq!(drawing["mirrored"], false);
    assert_eq!(drawing["owner_pane_side"], "time");
    assert_eq!(drawing["user_label_present"], true);
    let selection = &capture.scopes[&scopes[2]].value["drawing"];
    assert_eq!(selection["user_label_present"], true);
}

/// Criteria 1 and 2 of roadmap 5.4: an agent explains the running session
/// from a bundle alone, without a picture of the window — and the events
/// it carries continue through the very cursor `events.read` takes.
///
/// Everything here goes over the loopback socket into the running
/// instance: capture, manifest, paged read, reassembly, digest.
#[test]
fn an_evidence_bundle_explains_the_session_without_an_image_and_its_events_keep_reading() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(12);
    run_frame(&mut app, &ctx);
    let (directory, mut client) = evidence_gateway(&mut app, &ctx, "explains", true, 8);

    let response = remote_call(
        &mut app,
        &ctx,
        &mut client,
        "evidence.capture",
        serde_json::json!({ "scopes": EVIDENCE_TEST_SCOPES }),
    );
    let manifest = success_result(&response).clone();
    assert!(
        manifest["screenshot"].is_null(),
        "nothing was rasterised and the manifest does not pretend otherwise"
    );

    let bytes = read_evidence_bundle(&mut app, &ctx, &mut client, &manifest);
    let document: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

    // The digest the manifest attests is the digest of what came back.
    assert_eq!(
        quantick_control::canonical::raw_digest(&bytes),
        manifest["content_digest"].as_str().unwrap(),
        "the chunks are byte runs of the canonical text the manifest hashed"
    );

    // Who and what: instance, session, build, host, one capture revision.
    assert_eq!(document["instance_id"], manifest["instance_id"]);
    assert_eq!(document["session_id"], manifest["session_id"]);
    assert_eq!(document["capture_revision"], manifest["capture_revision"]);
    let system = &document["environment"]["system"];
    assert_eq!(system["application"], "quantick");
    assert_eq!(system["application_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(system["target_os"], std::env::consts::OS);
    assert!(system["control_protocol_version"].as_u64().unwrap() >= 1);
    assert_eq!(document["environment"]["graphics_backend"], "glow");
    assert!(
        document["environment"]["process_uptime_ms"]
            .as_i64()
            .unwrap()
            >= 0
    );

    // The session itself: the workspace, the market, the chart, the frame
    // cost and what is on screen, all at one revision.
    let scopes = &document["snapshot"]["scopes"];
    for scope in EVIDENCE_TEST_SCOPES {
        assert!(
            scopes[scope].is_object(),
            "{scope} is missing from the bundle"
        );
    }
    assert_eq!(
        scopes["feed.status"]["value"]["tabs"][0]["active_symbol"],
        "TESTUSDT"
    );
    assert!(
        scopes["chart.summary"]["value"]["panes"][0]["closed_bar_count"]
            .as_str()
            .is_some_and(|count| count.parse::<u64>().is_ok_and(|count| count > 0)),
        "the chart says how many bars it holds"
    );
    assert!(
        !scopes["scene.controls"]["value"]["controls"]
            .as_array()
            .unwrap()
            .is_empty(),
        "the scene names what is on screen"
    );

    // Criterion 2: the events came with it, and the cursor keeps going.
    let cursor = document["events"]["next_cursor"].clone();
    assert!(cursor.is_object(), "the bundle carries a usable cursor");
    let continued = remote_call(
        &mut app,
        &ctx,
        &mut client,
        "events.read",
        serde_json::json!({ "cursor": cursor }),
    );
    let page = success_result(&continued);
    assert!(
        page["next_cursor"]["next_sequence"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            >= document["events"]["next_cursor"]["next_sequence"]
                .as_str()
                .unwrap()
                .parse::<u64>()
                .unwrap(),
        "reading from the bundle's cursor continues the same journal"
    );

    close_test_gateway(&mut app, &ctx, &directory);
}

/// An image can be claimed only in the frame that holds it: `begin_frame`
/// drops an unclaimed one when the frame ends. A loaded machine can spend the
/// frame's whole request budget before the parked captures are served, and a
/// capture held back on that budget lost the picture it parked for, waited
/// out its deadline, and reported `frame_not_delivered` for a frame that was
/// delivered (#413, #416, #417). This spends the budget on purpose.
#[test]
fn a_parked_capture_claims_its_image_in_a_frame_whose_budget_is_already_spent() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(6);
    run_frame(&mut app, &ctx);
    let (directory, mut client) = evidence_gateway(&mut app, &ctx, "image-over-budget", true, 4);

    let request_id = client
        .send(
            "evidence.capture",
            serde_json::json!({ "scopes": ["scene.controls"], "screenshot": true }),
        )
        .expect("the request is sent");
    assert_eq!(run_frames_until_capture_parks(&mut app, &ctx), 1);

    let mut access = app
        .control
        .control_access
        .take()
        .expect("control access is installed");
    access.publish_screenshot_for_test(&mut app, test_screenshot(320, 200));
    access.begin_frame_over_budget_for_test(&mut app, &ctx);
    let still_parked = access.awaiting_screenshot_for_test();
    app.control.control_access = Some(access);
    assert_eq!(
        still_parked, 0,
        "the capture is served in the frame that holds its image, whatever that frame has spent"
    );

    let response = client.read().expect("the gateway answered");
    assert_eq!(response.request_id, request_id);
    let manifest = success_result(&response);
    assert_eq!(
        manifest["screenshot"]["capture_revision"], manifest["capture_revision"],
        "the image is stamped with the capture that parked for it"
    );
    assert!(
        !manifest["coverage"]["not_captured"]
            .as_array()
            .expect("the coverage lists what is missing")
            .contains(&serde_json::json!({
                "subject": "screenshot",
                "reason": "frame_not_delivered"
            })),
        "a delivered frame is never reported as undelivered"
    );

    close_test_gateway(&mut app, &ctx, &directory);
}

/// The captures parked behind the first one on a frame whose budget is spent.
/// The first claims the image; the image is then gone, and the rest are held
/// back on time. Held back without asking the window for another frame, they
/// waited on an image nothing had requested until their deadline answered
/// them with a bare timeout. A held-back capture now asks for the next frame,
/// and claims it when it comes, however loaded that frame is too.
#[test]
fn captures_parked_behind_the_first_ask_for_the_next_frame_when_the_budget_is_spent() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(6);
    run_frame(&mut app, &ctx);
    let (directory, mut client) =
        evidence_gateway(&mut app, &ctx, "second-image-over-budget", true, 4);

    let sent: Vec<_> = (0..2)
        .map(|_| {
            client
                .send(
                    "evidence.capture",
                    serde_json::json!({ "scopes": ["scene.controls"], "screenshot": true }),
                )
                .expect("the request is sent")
        })
        .collect();
    let deadline = std::time::Instant::now() + GATEWAY_TEST_WAIT;
    // Both must be parked at once. The helper returns on the first frame once
    // one is, so this loop sleeps too, or its back-to-back frames would starve
    // the reader thread the second request still has to cross.
    while run_frames_until_capture_parks(&mut app, &ctx) < 2 {
        assert!(
            std::time::Instant::now() < deadline,
            "both captures did not park within {GATEWAY_TEST_WAIT:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    let mut access = app
        .control
        .control_access
        .take()
        .expect("control access is installed");
    access.publish_screenshot_for_test(&mut app, test_screenshot(320, 200));
    access.begin_frame_over_budget_for_test(&mut app, &ctx);
    let (parked, armed) = (
        access.awaiting_screenshot_for_test(),
        access.screenshot_armed_for_test(),
    );
    assert_eq!(parked, 1, "the first capture claimed the frame's image");
    assert!(
        armed,
        "the capture still parked asks the window for the next frame"
    );
    access.publish_screenshot_for_test(&mut app, test_screenshot(320, 200));
    access.begin_frame_over_budget_for_test(&mut app, &ctx);
    let parked = access.awaiting_screenshot_for_test();
    app.control.control_access = Some(access);
    assert_eq!(parked, 0, "and claims that frame when it arrives");

    // Two response workers encode the two bundles, so the answers can arrive
    // in either order; each is matched to its own request.
    let mut answered = Vec::new();
    for _ in 0..sent.len() {
        let response = client.read().expect("the gateway answered");
        assert!(
            sent.contains(&response.request_id),
            "an answer to a request this test sent"
        );
        assert!(
            !answered.contains(&response.request_id),
            "each request is answered once"
        );
        answered.push(response.request_id.clone());
        let manifest = success_result(&response);
        assert_eq!(
            manifest["screenshot"]["capture_revision"], manifest["capture_revision"],
            "each capture carries its own image, stamped with its own revision"
        );
    }

    close_test_gateway(&mut app, &ctx, &directory);
}

/// The tier's rate class, proved rather than asserted: with nothing asked
/// for, the evidence path costs the frame nothing at all — no store is
/// touched, no image is requested, no capture is built.
#[test]
fn evidence_costs_the_frame_nothing_until_a_client_asks_for_it() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(8);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("evidence-idle");
    grant_annotate_for_test(&mut app, "all-reads,observe.evidence,observe.screenshot");
    enable_test_gateway(&mut app, &ctx, &directory, 4);

    for _ in 0..30 {
        run_frame(&mut app, &ctx);
    }
    let access = app
        .control
        .control_access
        .as_ref()
        .expect("control access is installed");
    assert_eq!(
        access.awaiting_screenshot_for_test(),
        0,
        "no capture is waiting, so no frame was ever asked to rasterise"
    );

    close_test_gateway(&mut app, &ctx, &directory);
}

/// Reproducible application-frame comparison for control-plane PRs.
///
/// This is ignored because timing assertions do not belong in CI. Run the
/// exact test on `origin/main` and the candidate branch on the same host,
/// alternating order between samples. The normal frame never calls the
/// observer registry; this workload makes any accidental docking cost
/// visible while live batches are continuously drained and painted.
#[test]
#[ignore = "manual shared-host APP_HEALTH_SUMMARY comparison"]
fn control_idle_dense_replay_benchmark() {
    const WARMUP_FRAMES: u64 = 30;
    const MEASURED_FRAMES: u64 = 600;
    const TRADES_PER_FRAME: u64 = 64;

    let ctx = egui::Context::default();
    let (mut app, events, _commands, _book) = test_app();
    app.active_tab_mut()
        .flow_pane
        .spec
        .retain(crate::state::BarSpec::Tick(16));
    app.active_tab_mut().apply_spec_changes();
    app.active_tab_mut().apply_spec_changes();
    events
        .try_send(FeedEvent::Backfilled((1..=8_000).map(trade).collect()))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);

    let mut next_trade = 8_001;
    for _ in 0..WARMUP_FRAMES {
        let after = next_trade + TRADES_PER_FRAME;
        events
            .try_send(FeedEvent::LiveBatch(
                (next_trade..after).map(trade).collect(),
            ))
            .unwrap();
        next_trade = after;
        run_frame(&mut app, &ctx);
    }

    let started = Instant::now();
    let mut frame_cpu_ms = Vec::with_capacity(MEASURED_FRAMES as usize);
    for _ in 0..MEASURED_FRAMES {
        let after = next_trade + TRADES_PER_FRAME;
        events
            .try_send(FeedEvent::LiveBatch(
                (next_trade..after).map(trade).collect(),
            ))
            .unwrap();
        next_trade = after;
        let frame_started = Instant::now();
        run_frame(&mut app, &ctx);
        frame_cpu_ms.push(frame_started.elapsed().as_secs_f64() * 1_000.0);
    }
    let elapsed = started.elapsed().as_secs_f64();
    frame_cpu_ms.sort_by(f64::total_cmp);
    let average = frame_cpu_ms.iter().sum::<f64>() / frame_cpu_ms.len() as f64;
    let p99_index = (frame_cpu_ms.len() * 99).div_ceil(100).saturating_sub(1);
    let p99 = frame_cpu_ms[p99_index];
    let worst = *frame_cpu_ms.last().unwrap();
    let trades_per_second = MEASURED_FRAMES as f64 * TRADES_PER_FRAME as f64 / elapsed;
    println!(
        "CONTROL_IDLE_DENSE_REPLAY {{\"frame_cpu_ms\":{average:.6},\"frame_p99_ms\":{p99:.6},\"frame_worst_ms\":{worst:.6},\"feed_arrival_ms\":{:?},\"trades_per_s\":{trades_per_second:.3},\"frames\":{MEASURED_FRAMES},\"trades_per_frame\":{TRADES_PER_FRAME}}}",
        app.active_tab().link.trade_arrival_ms()
    );
}

/// The window's attention adapter puts a toast on the toast lane and a popup
/// in the popup, each attributed, and neither on the other's lane.
#[test]
fn the_window_routes_each_notification_to_its_own_lane() {
    let (mut app, _commands) = app_with_history(4);
    let mut access = crate::control::ControlAccess::new();
    let actor = crate::app::control_host::tests::fake::FakeWindow::assistant();
    let toast = serde_json::json!({ "message": "hello" });
    crate::control::invoke_action(&mut app, &mut access, &actor, "notify.toast", toast)
        .expect("a toast within budget is raised");
    assert_eq!(
        app.surfaces.toast.model_state.message(),
        Some("hello — fake assistant (agent)")
    );
    assert!(app.surfaces.agent_popup.model_state.pending().is_none());

    let popup = serde_json::json!({ "message": "look at the bid" });
    crate::control::invoke_action(&mut app, &mut access, &actor, "notify.popup", popup)
        .expect("a popup within budget is raised");
    let shown = app
        .surfaces
        .agent_popup
        .model_state
        .pending()
        .expect("the popup is open");
    assert_eq!(shown.message, "look at the bid");
    assert_eq!(shown.author, "fake assistant (agent)");
    assert_eq!(
        app.surfaces.toast.model_state.message(),
        Some("hello — fake assistant (agent)"),
        "a popup posts nothing to the toast lane"
    );
}

/// An agent's `notify.sound` reports every refusal, not only the first of a
/// run, and leaves the trader's alarm-failure state alone: that state decides
/// whether the *alarm* toast shows, and an assistant's call is not an alarm.
#[test]
fn every_refused_agent_sound_is_reported_and_the_alarm_state_is_untouched() {
    struct Refusing;
    impl crate::audio::AlertSink for Refusing {
        fn play(&mut self, _cues: &[crate::audio::Cue]) -> Result<(), &'static str> {
            Err("no audio output device could be opened")
        }
    }
    let (mut app, _commands) = app_with_history(4);
    app.audio.alerts = Box::new(Refusing);
    for call in 0..2 {
        assert_eq!(
            quantick_control_handlers::notify::AttentionHost::attention(app.as_window())
                .sound_alert()
                .as_deref(),
            Some("no audio output device could be opened"),
            "call {call} must report the refusal, not claim it was heard"
        );
    }
    assert_eq!(
        app.audio.alert_failure, None,
        "an agent's sound call must not mark the trader's alarm as already reported"
    );
}

/// C19: every canvas action runs through the control plane with a readable
/// result, and the observer scene names a control that operates it: the
/// window menu, a layout, minimize, maximize, restore, remove, add widget,
/// float, dock, park, pop out and return.
#[test]
fn canvas_actions_drive_through_the_control_plane() {
    use quantick_control_handlers::canvas as wire;
    let (mut app, _evt, _cmd, _book) = test_app();
    let ctx = egui::Context::default();
    let size = TEST_WINDOW;
    let settle = |app: &mut QuantickApp| {
        for _ in 0..4 {
            run_frame_at(app, &ctx, size);
        }
    };
    settle(&mut app);
    let mut seen = std::collections::BTreeSet::new();
    let look = |app: &QuantickApp, seen: &mut std::collections::BTreeSet<String>| {
        let scene = observer_scene(app);
        let controls = scene["controls"]
            .as_array()
            .expect("a control list")
            .clone();
        seen.extend(
            controls
                .iter()
                .filter_map(|control| control["capability_id"].as_str().map(str::to_owned)),
        );
    };
    let call = |app: &mut QuantickApp, id: &str, input: serde_json::Value| {
        let origin = crate::control::ActionOrigin::Human;
        let out = app
            .control_action(id, 1, origin, input)
            .unwrap_or_else(|error| panic!("{id}: {error:?}"));
        settle(app);
        out
    };
    let open = call(
        &mut app,
        wire::OPEN_WINDOW_MENU_CAPABILITY_ID,
        serde_json::json!({}),
    );
    assert_eq!(open["open"], true, "the window menu reads back open");
    look(&app, &mut seen);
    let picked = call(
        &mut app,
        wire::PICK_LAYOUT_CAPABILITY_ID,
        serde_json::json!({ "preset_id": "time+flow" }),
    );
    assert_eq!(picked["preset_id"], "time+flow");
    app.surfaces
        .canvas_popovers
        .update(quantick_ui_model::canvas_popovers::Intent::SetLayoutOpen(
            true,
        ));
    settle(&mut app);
    look(&app, &mut seen);
    let added = call(
        &mut app,
        wire::ADD_WIDGET_CAPABILITY_ID,
        serde_json::json!({ "widget_id": "timeframe-chart" }),
    );
    let slot = added["slot"].as_u64().expect("the added chart's slot") as u32;
    assert!(
        added["panes"]
            .as_array()
            .is_some_and(|panes| panes.iter().any(|pane| pane["mode"] == "floating"))
    );
    app.surfaces
        .canvas_popovers
        .update(quantick_ui_model::canvas_popovers::Intent::SetAddOpen(true));
    settle(&mut app);
    look(&app, &mut seen);
    let pane = serde_json::json!({ "slot": slot });
    let docked = call(
        &mut app,
        wire::DOCK_CAPABILITY_ID,
        serde_json::json!({ "slot": slot, "edge": "left" }),
    );
    assert_eq!(docked["preset_id"], "time+time+flow");
    let floated = call(&mut app, wire::FLOAT_CAPABILITY_ID, pane.clone());
    assert_eq!(floated["changed"], true);
    look(&app, &mut seen);
    let parked = call(
        &mut app,
        wire::PARK_CAPABILITY_ID,
        serde_json::json!({ "slot": slot, "corner": "top_left" }),
    );
    assert!(parked["panes"].is_array());
    app.surfaces.remove_chart.update_scoped(
        app.runtime.tabs.active_id(),
        quantick_ui_model::remove_chart::Intent::SetMenuOpen(Some(slot)),
    );
    settle(&mut app);
    look(&app, &mut seen);
    let out = call(&mut app, wire::POP_OUT_CAPABILITY_ID, pane.clone());
    assert!(
        out["panes"]
            .as_array()
            .is_some_and(|panes| panes.iter().any(|pane| pane["mode"] == "os_window"))
    );
    app.surfaces.remove_chart.update_scoped(
        app.runtime.tabs.active_id(),
        quantick_ui_model::remove_chart::Intent::SetMenuOpen(Some(slot)),
    );
    settle(&mut app);
    look(&app, &mut seen);
    let back = call(&mut app, wire::RETURN_CAPABILITY_ID, pane.clone());
    assert_eq!(back["changed"], true);
    let time = app.active_tab().canvas.state.tree().panes()[0].0;
    let time_pane = serde_json::json!({ "slot": time });
    app.surfaces.remove_chart.update_scoped(
        app.runtime.tabs.active_id(),
        quantick_ui_model::remove_chart::Intent::SetMenuOpen(Some(time)),
    );
    settle(&mut app);
    look(&app, &mut seen);
    call(&mut app, wire::MAXIMIZE_CAPABILITY_ID, time_pane.clone());
    app.surfaces.remove_chart.update_scoped(
        app.runtime.tabs.active_id(),
        quantick_ui_model::remove_chart::Intent::SetMenuOpen(Some(time)),
    );
    settle(&mut app);
    look(&app, &mut seen);
    call(&mut app, wire::RESTORE_CAPABILITY_ID, time_pane.clone());
    let folded = call(&mut app, wire::MINIMIZE_CAPABILITY_ID, time_pane.clone());
    assert_eq!(folded["changed"], true);
    look(&app, &mut seen);
    call(&mut app, wire::RESTORE_CAPABILITY_ID, time_pane);
    app.surfaces.remove_chart.update_scoped(
        app.runtime.tabs.active_id(),
        quantick_ui_model::remove_chart::Intent::SetMenuOpen(Some(slot)),
    );
    settle(&mut app);
    look(&app, &mut seen);
    let removed = call(
        &mut app,
        wire::REMOVE_CAPABILITY_ID,
        serde_json::json!({ "slot": slot, "confirm": true }),
    );
    assert_eq!(removed["changed"], true);
    for id in [
        wire::OPEN_WINDOW_MENU_CAPABILITY_ID,
        wire::PICK_LAYOUT_CAPABILITY_ID,
        wire::MINIMIZE_CAPABILITY_ID,
        wire::MAXIMIZE_CAPABILITY_ID,
        wire::RESTORE_CAPABILITY_ID,
        wire::REMOVE_CAPABILITY_ID,
        wire::ADD_WIDGET_CAPABILITY_ID,
        wire::FLOAT_CAPABILITY_ID,
        wire::DOCK_CAPABILITY_ID,
        wire::PARK_CAPABILITY_ID,
        wire::POP_OUT_CAPABILITY_ID,
        wire::RETURN_CAPABILITY_ID,
    ] {
        assert!(
            seen.contains(id),
            "no scene control operates {id}: {seen:?}"
        );
    }
}
