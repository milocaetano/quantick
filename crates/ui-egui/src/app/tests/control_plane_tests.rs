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

/// A folded pane leaves nothing behind: no frame geometry, no viewport, no
/// scene canvas and no visible workspace row; the pane left open keeps all
/// of them. Which panes a fold draws is `canvas_model_tests`'s; this is the
/// window clearing what it no longer paints.
#[test]
fn a_folded_pane_leaves_no_geometry_scene_canvas_or_visible_row() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(40);
    run_frame(&mut app, &ctx);
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    // One pending context pane is built per frame.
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
    for pane in [&tab.flow_pane, &tab.time_panes[0]] {
        let frame = &pane.frame;
        assert!(frame.chart_area.is_none() && frame.plot_area.is_none());
        assert!(frame.price_gutter.is_none());
        let viewport = crate::control::chart::viewport_snapshot(pane);
        assert!(!viewport.geometry_available);
        assert_eq!(viewport.visible_start_slot.0, 0);
        assert_eq!(viewport.visible_end_slot_exclusive.0, 0);
        assert!(viewport.price_range.is_none());
    }
    assert!(tab.time_panes[1].frame.chart_area.is_some());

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
    let ids = scene_control_ids(&capture.scopes[&scopes[0]].value);
    for id in hidden_ids {
        assert!(!ids.contains(&format!("pane.{id}.canvas")), "{id}");
    }
    assert!(ids.contains(&format!("pane.{visible_id}.canvas")));
    let visible: Vec<_> = capture.scopes[&scopes[1]].value["tabs"][0]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|pane| pane["visible"] == true)
        .map(|pane| pane["pane_id"].clone())
        .collect();
    assert_eq!(visible, [serde_json::json!(visible_id.to_string())]);
    // The tab's own folds reach the wire: the flow pane is away, the context
    // column is not, and each pane says whether it is collapsed.
    let row = &capture.scopes[&scopes[1]].value["tabs"][0];
    assert_eq!(
        (&row["flow_collapsed"], &row["context_collapsed"]),
        (&true.into(), &false.into())
    );
    let mut collapsed: Vec<_> = (row["panes"].as_array().unwrap().iter())
        .filter(|pane| pane["collapsed"] == true)
        .map(|pane| pane["pane_id"].clone())
        .collect();
    let mut expected: Vec<_> = hidden_ids
        .iter()
        .map(|id| serde_json::json!(id.to_string()))
        .collect();
    collapsed.sort_by_key(ToString::to_string);
    expected.sort_by_key(ToString::to_string);
    assert_eq!(collapsed, expected);
}

/// The scene names what the frame painted, under names a frame passing or
/// a dock toggle cannot change. The status corner stands in it with the
/// rectangle it was drawn at; a click opens the popup, and the scene then
/// lists the calls that operate it. Their order is `feed_status_tests`'s.
#[test]
fn the_scene_names_what_the_frame_painted() {
    let (mut app, _notices, _channels) = test_app_with_notices();
    let ctx = egui::Context::default();
    app.active_tab_mut().link.forced_stall = Some(quantick_sources::stall::ForcedStall::Silent);
    run_frame(&mut app, &ctx);
    let first = observer_scene(&app);
    let chip = scene_control(&first, "feed_status.chip");
    assert_eq!(
        (&chip["label"], &chip["role"]),
        (&"quiet".into(), &"toggle".into())
    );
    assert!(
        chip["bounds"].is_object(),
        "the one control with no capability behind it has to be reachable by its rectangle"
    );
    assert!(
        !scene_control_ids(&first).contains(&"feed_status.reconnect".to_owned()),
        "a control behind a click is not on screen"
    );
    run_frame(&mut app, &ctx);
    let before = scene_control_ids(&first);
    assert_eq!(
        before,
        scene_control_ids(&observer_scene(&app)),
        "a frame passing may not rename anything on screen"
    );

    // The identifiers are not positions in disguise: the dock's strip of
    // tabs sits ahead of the chart canvases, so toggling it moves every
    // control after it, and none of them may be renamed by that alone.
    let dock_was_open = app.surfaces.dock.visible();
    app.surfaces.dock.toggle_visible();
    run_frame(&mut app, &ctx);
    let after = scene_control_ids(&observer_scene(&app));
    assert_ne!(
        after.iter().any(|id| id.starts_with("dock.")),
        dock_was_open,
        "switching the dock changes what is on screen"
    );
    let survivors: Vec<&String> = before
        .iter()
        .filter(|id| id.starts_with("tool_rail.") || id.starts_with("toolbar."))
        .collect();
    assert!(!survivors.is_empty(), "the rail and toolbar are on screen");
    for id in survivors {
        assert!(after.contains(id), "{id} kept its place and its name");
    }

    let chip_rect = app
        .chrome_reads()
        .feed_drawn()
        .chip
        .expect("the corner is up");
    click_chart(&mut app, &ctx, chip_rect.center());
    let scene = observer_scene(&app);
    let calls: Vec<&str> = scene["controls"]
        .as_array()
        .expect("the scene reports a control list")
        .iter()
        .filter(|control| {
            control["control_id"]
                .as_str()
                .is_some_and(|id| id.starts_with("feed_status."))
        })
        .filter_map(|control| control["capability_id"].as_str())
        .collect();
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

/// The scripted restart needs a recording and a closed round trip under it:
/// on a live feed, or before a trade has closed, the hook stays armed and
/// asks nothing of the transport. Then it seeks once and is consumed, so a
/// second frame asks for nothing: an env var is a request for this run, not
/// a standing rule.
#[test]
fn the_replay_restart_hook_seeks_once_on_a_recording_after_its_trades() {
    let (mut app, evt_tx, mut cmd_rx, _book_tx) = test_app();
    let apply = |app: &mut QuantickApp| {
        (app.chrome.harness).apply_replay_restart(&mut app.runtime.tabs, &app.config);
        app.chrome.harness.replay_restart_after()
    };
    // Whatever the startup already asked the feed for is not the subject.
    while cmd_rx.try_recv().is_ok() {}
    app.chrome.harness.arm_replay_restart(1);
    assert_eq!(
        apply(&mut app),
        Some(1),
        "a live feed has no timeline to seek"
    );
    assert!(
        cmd_rx.try_recv().is_err(),
        "nothing was asked of the transport"
    );

    let dir = crate::scratch::ScratchDir::new("replay-restart-hook");
    app.active_tab_mut()
        .paper
        .redirect_history_dir(dir.join("journal"));
    crate::shell::play_detached(
        app.active_tab_mut(),
        replay_test_support::detached_link(recording_at(&dir)),
    );
    while cmd_rx.try_recv().is_ok() {}
    assert_eq!(
        apply(&mut app),
        Some(1),
        "the seek fired before a trade had closed"
    );

    // Drain, buy, drain, close, drain: the hook counts closed round trips.
    let feed = |app: &mut QuantickApp, event| {
        evt_tx.try_send(event).unwrap();
        let tab_id = app.runtime.tabs.active_id();
        app.active_tab_mut().drain_feed(tab_id);
    };
    feed(&mut app, FeedEvent::Backfilled(vec![trade(2)]));
    app.apply_toolbar_action(ToolbarAction::PaperBuy);
    feed(&mut app, FeedEvent::Live(trade(4)));
    app.apply_toolbar_action(ToolbarAction::PaperClose);
    feed(&mut app, FeedEvent::Live(trade(6)));
    assert_eq!(app.active_tab().paper.session_trades().len(), 1);

    assert_eq!(apply(&mut app), None, "the hook is consumed");
    assert!(
        matches!(
            cmd_rx.try_recv(),
            Ok(FeedCommand::Replay(ReplayControl::Restart))
        ),
        "the transport was asked for its own Restart"
    );
    assert_eq!(apply(&mut app), None);
    assert!(cmd_rx.try_recv().is_err(), "the seek repeated itself");
    let _ = std::fs::remove_dir_all(&dir);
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
    assert_eq!(
        tab.layout,
        quantick_stores::config::DeclaredLayout::TimeAndFlow
    );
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

/// A socket client discovers the running application and reads it: a frame
/// whose request budget is already spent leaves the request queued, and the
/// next application frames serve it. Application frames drain the queue;
/// the socket thread never does. That a read moves no module revision is
/// `projection_tests`'; the drain's ceilings are the gateway's own tests'.
#[test]
fn gateway_client_reads_the_running_application() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(12);
    let directory = gateway_test_directory("read");
    let _descriptor_path = enable_test_gateway(&mut app, &ctx, &directory, 8);
    let discovery =
        quantick_control_local::client::discover_in(&directory, &gateway_test_options()).unwrap();
    assert!(discovery.issues.is_empty());
    let mut client = discovery.select(None).unwrap();
    let chart = quantick_control::id::PermissionId::new("observe.chart").unwrap();
    assert!(client.effective_scopes().contains(&chart));

    let request_id = client
        .send(
            crate::control::SNAPSHOT_CAPABILITY_ID,
            serde_json::json!({
                "scopes": ["system.info", "workspace.summary", "chart.summary"]
            }),
        )
        .unwrap();
    wait_for_queued_gateway_requests(&app, 1);
    let mut access = app.control.control_access.take().expect("installed");
    access.begin_frame_over_budget_for_test(&mut app, &ctx);
    let leftover = access.queued_requests_for_test();
    app.control.control_access = Some(access);
    assert_eq!(leftover, 1, "a spent frame leaves the request for the next");
    // Under a 250-microsecond per-frame budget a loaded machine can need more
    // than one frame, which is the budget working, not the drain failing.
    drain_gateway_requests(&mut app, &ctx);
    let response = client.read().unwrap();
    assert_eq!(response.request_id, request_id);
    let result = success_result(&response);
    assert_eq!(
        result["scopes"]["chart.summary"]["value"]["panes"][0]["closed_bar_count"],
        "12"
    );
    assert_eq!(
        result["scopes"]["workspace.summary"]["value"]["tabs"][0]["symbol"],
        "TESTUSDT"
    );

    close_test_gateway(&mut app, &ctx, &directory);
}

/// Every registered scope, captured once over the real split window,
/// validates against its schema, and the pane-addressed ones name both panes
/// by the ids and focus the rest of the capture uses. Each scope's rows are
/// its owner test's; this is the window feeding all of them alike.
#[test]
fn every_scope_over_the_real_window_validates_and_names_panes_alike() {
    let (mut h, _commands) = split_harness(80);
    // Not the time pane the split already focuses, so the reads follow focus.
    h.state_mut().active_tab_mut().focus = PaneSide::Flow;
    let app = h.state();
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
        .capture(app, &observer_instance(), &scopes)
        .unwrap()
        .into_serialized()
        .unwrap();
    assert!(capture.omitted_scopes.is_empty());
    assert_eq!(capture.scopes.len(), descriptors.len());
    for (scope_id, schema) in &descriptors {
        let value = &capture.scopes[scope_id].value;
        quantick_control::schema::validate_instance(schema, value)
            .unwrap_or_else(|error| panic!("{scope_id} instance is invalid: {error}"));
    }
    let value = |scope: &str| &capture.scopes[&observer_scope(scope)].value;

    let flow_id = app.active_tab().pane(PaneSide::Flow).id.to_string();
    let time_id = app.active_tab().pane(PaneSide::Time(0)).id.to_string();
    for scope in [
        "analysis.indicators",
        "analysis.drawings",
        "orderflow.footprint",
    ] {
        let mut panes: Vec<_> = value(scope)["tabs"][0]["panes"]
            .as_array()
            .unwrap_or_else(|| panic!("{scope} publishes a pane list"))
            .iter()
            .map(|pane| (pane["side"].clone(), pane["pane_id"].clone()))
            .collect();
        panes.sort_by_key(|(side, _)| side.to_string());
        assert_eq!(
            panes,
            [
                ("flow".into(), flow_id.clone().into()),
                ("time".into(), time_id.clone().into())
            ],
            "{scope} names each pane by side and by the capture's ids"
        );
    }
    let selection = value("interaction.selection");
    assert_eq!(selection["focused_pane_side"], "flow");
    assert_eq!(selection["focused_pane_id"], flow_id);
    let workspace = &value("workspace.summary")["tabs"][0];
    assert_eq!(
        (&workspace["layout"], &workspace["focused_pane"]),
        (&"time_and_flow".into(), &"flow".into())
    );
    let panes = value("chart.summary")["panes"].as_array().unwrap();
    assert_eq!(panes.len(), 2, "the split reads both panes");
    assert!(panes.iter().all(|pane| pane["feed_id"] == "binance"));
    let focused: Vec<_> = (panes.iter())
        .filter(|pane| pane["focused"] == true)
        .map(|pane| (pane["pane_id"].clone(), pane["symbol"].clone()))
        .collect();
    assert_eq!(focused, [(flow_id.into(), "TESTUSDT".into())]);
    let paper = &value("session.paper")["tabs"][0];
    assert_eq!(
        (&paper["provenance"], &paper["symbol"]),
        (&"paper_trading_session_ledger".into(), &"TESTUSDT".into())
    );
    let feed = &value("feed.status")["tabs"][0];
    assert_eq!(feed["history_trade_count"], "80");
    assert_eq!(feed["provenance"]["price"], "venue_or_broker_trade");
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
/// 1458 allocations, 97720 bytes on Windows once the heat took per-asset
/// profiles and a band its date; the same room again.
const CORE_CAPTURE_MAX_ALLOCS: u64 = 1480;
const CORE_CAPTURE_MAX_ALLOC_BYTES: u64 = 98000;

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

/// The pointer resolves, from the frame it moved in, the exact bar under it
/// and the canvas the scene names with its rectangle; over the time chart of
/// a split it hits that chart's own copy of an all-charts mark. No capture
/// carries the text the trader typed into the mark or the feed's notice.
#[test]
fn the_cursor_resolves_the_bar_canvas_and_mark_under_the_pointer() {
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
        &quantick_drawings::DrawingBand::Price,
        ChartPoint::at_time(slot as f32 + 0.5, price, Some(time)),
        |tool| quantick_drawings::NewDrawing::explicit(
            quantick_drawings::DrawingStyle::default(),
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

    let mut registry = crate::control::standard_registry().unwrap();
    let scopes = [
        observer_scope("feed.status"),
        observer_scope("interaction.cursor"),
        observer_scope("interaction.selection"),
        observer_scope("scene.controls"),
    ];
    let mut point_at = |h: &mut AppHarness, position| {
        step_events(h, vec![egui::Event::PointerMoved(position)]);
        let capture = (registry.capture(h.state(), &observer_instance(), &scopes))
            .unwrap()
            .into_serialized()
            .unwrap();
        assert!(
            !serde_json::to_string(&capture).unwrap().contains(CANARY),
            "observer output redacts user text"
        );
        scopes
            .clone()
            .map(|scope| capture.scopes[&scope].value.clone())
    };

    // A closed bar the flow chart shows.
    let (bar_slot, position) = {
        let pane = &h.state().active_tab().flow_pane;
        let (start, end) = pane.visible_slots().expect("the pane is drawn");
        let bar_slot = (start + end.min(pane.closed_slots())) / 2;
        let chart = (pane.frame.chart_area)
            .expect("the pane reported its rect")
            .egui();
        let right = pane.frame.candles_right.unwrap_or_else(|| chart.right());
        let x = (pane.model.viewport).x_center(bar_slot, right, pane.slots());
        (bar_slot, egui::pos2(x, chart.center().y))
    };
    let [_, cursor, _, scene] = point_at(&mut h, position);
    let pointer = &cursor["pointer"];
    let expected = serde_json::Value::from(bar_slot.to_string());
    assert_eq!(
        (&pointer["slot"], &pointer["bar"]["slot"]),
        (&expected, &expected)
    );
    assert_eq!(
        (&pointer["bar"]["state"], &pointer["symbol"]),
        (&"closed".into(), &"TESTUSDT".into())
    );
    let available = |reading: &serde_json::Value| reading["available"] == true;
    for reading in ["pointer_availability", "semantic_scene"] {
        assert!(available(&cursor[reading]), "{reading}");
    }
    assert!(available(&pointer["control_id_availability"]));
    let under = pointer["control_id"]
        .as_str()
        .expect("the pointer resolves to a control");
    let flow_id = h.state().active_tab().flow_pane.id;
    assert_eq!(under, format!("pane.{flow_id}.canvas"));
    assert_eq!(pointer["pane_id"], flow_id.to_string());
    let control = scene_control(&scene, under);
    assert_eq!(
        (&control["role"], &control["owner"]["kind"]),
        (&"canvas".into(), &"tab".into())
    );
    assert!(
        control["bounds"]["width_pt"].is_string(),
        "a canvas has its rectangle"
    );

    // The mark on the time chart: every chart of the market holds it itself,
    // so the hit is the time chart's own copy, not a mirror of the flow's.
    let time_chart = (h.state().active_tab().pane(PaneSide::Time(0)).frame)
        .chart_area
        .expect("time pane reported its rect")
        .egui();
    let y = price_y(h.state(), PaneSide::Time(0), price);
    let [feed, cursor, selection, _] = point_at(&mut h, egui::pos2(time_chart.center().x, y));
    assert_eq!(
        feed["tabs"][0]["notice"],
        serde_json::json!({
            "kind": "attention",
            "headline_present": true,
            "next_step_present": true,
            "text_availability": "redacted_pending_attention_scope",
        })
    );
    let drawing = &cursor["pointer"]["drawing"];
    assert_eq!(drawing["mirrored"], false);
    assert_eq!(drawing["owner_pane_side"], "time");
    assert_eq!(drawing["user_label_present"], true);
    assert_eq!(selection["drawing"]["user_label_present"], true);
}

/// Criteria 1 and 2 of roadmap 5.4: an agent explains the running session
/// from a bundle alone, without a picture of the window, and the events it
/// carries continue through the very cursor `events.read` takes.
///
/// Everything here goes over the loopback socket into the running instance:
/// capture, manifest, paged read, reassembly, digest. What a bundle omits
/// and redacts is `evidence_tests`'; this is the window filling it.
#[test]
fn an_evidence_bundle_explains_the_session_without_an_image_and_its_events_keep_reading() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(12);
    run_frame(&mut app, &ctx);
    let (directory, mut client) = evidence_gateway(&mut app, &ctx, "explains", true, 8);
    let descriptor_path = (app.control.control_access.as_ref())
        .and_then(ControlAccess::descriptor_path_for_test)
        .expect("the gateway published discovery");
    let descriptor: serde_json::Value =
        serde_json::from_slice(&std::fs::read(descriptor_path).unwrap()).unwrap();
    let token = descriptor["bearer_token"].as_str().expect("a bearer token");
    // Focus moves the journal records, so it holds more than the page asked.
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    app.active_tab_mut().focus = PaneSide::Flow;
    run_frame(&mut app, &ctx);

    let input = serde_json::json!({ "scopes": EVIDENCE_TEST_SCOPES, "event_limit": 1 });
    let response = remote_call(&mut app, &ctx, &mut client, "evidence.capture", input);
    let manifest = success_result(&response);
    assert!(
        manifest["screenshot"].is_null(),
        "nothing was rasterised and the manifest does not pretend otherwise"
    );
    let bytes = read_evidence_bundle(&mut app, &ctx, &mut client, &manifest);
    assert_eq!(
        quantick_control::canonical::raw_digest(&bytes),
        manifest["content_digest"].as_str().unwrap(),
        "the chunks are byte runs of the canonical text the manifest hashed"
    );
    assert!(
        !String::from_utf8_lossy(&bytes).contains(token),
        "the bearer token never reaches a bundle"
    );
    let document: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

    // Who and what: instance, session, build, host, one capture revision.
    for key in ["instance_id", "session_id", "capture_revision"] {
        assert_eq!(document[key], manifest[key], "{key}");
    }
    let environment = &document["environment"];
    let system = &environment["system"];
    assert_eq!(system["application"], "quantick");
    assert_eq!(system["application_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(system["target_os"], std::env::consts::OS);
    assert!(system["control_protocol_version"].as_u64().unwrap() >= 1);
    assert_eq!(environment["graphics_backend"], "glow");
    assert!(environment["process_uptime_ms"].as_i64().unwrap() >= 0);

    // The session itself, all at one revision.
    let scopes = &document["snapshot"]["scopes"];
    for scope in EVIDENCE_TEST_SCOPES {
        assert!(
            scopes[scope].is_object(),
            "{scope} is missing from the bundle"
        );
    }
    let feed = &scopes["feed.status"]["value"]["tabs"][0];
    assert_eq!(feed["active_symbol"], "TESTUSDT");
    let bars = &scopes["chart.summary"]["value"]["panes"][0]["closed_bar_count"];
    assert!(bars.as_str().is_some_and(|count| count != "0"), "{bars}");
    let controls = scopes["scene.controls"]["value"]["controls"].as_array();
    assert!(controls.is_some_and(|controls| !controls.is_empty()));

    // Criterion 2: the page the caller sized came with it, and its cursor
    // keeps reading the same journal.
    let events = &document["events"];
    assert_eq!(events["events"].as_array().map(Vec::len), Some(1));
    let sequence = |page: &serde_json::Value| {
        page["next_cursor"]["next_sequence"]
            .as_str()
            .and_then(|sequence| sequence.parse::<u64>().ok())
            .expect("a cursor names its next sequence")
    };
    assert!(sequence(events) > 2, "the journal held more than the page");
    let cursor = serde_json::json!({ "cursor": events["next_cursor"] });
    let continued = remote_call(&mut app, &ctx, &mut client, "events.read", cursor);
    assert!(sequence(&success_result(&continued)) >= sequence(events));

    close_test_gateway(&mut app, &ctx, &directory);
}

/// Evidence costs an idle frame nothing: with the tier granted and nothing
/// asked, no frame is asked to rasterise. Then two captures park, and the
/// frames that publish images have spent their request budget before the
/// service runs, as a loaded machine's do. An image lives for its frame
/// alone, so the first capture claims it there, whatever the frame spent
/// (#413, #416, #417); the one still parked asks for the next frame and
/// claims that. Each answer carries its own image, never reported as
/// undelivered.
#[test]
fn parked_captures_claim_images_in_spent_frames_and_idle_frames_ask_for_none() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(6);
    run_frame(&mut app, &ctx);
    let (directory, mut client) = evidence_gateway(&mut app, &ctx, "image-over-budget", true, 4);
    for _ in 0..30 {
        run_frame(&mut app, &ctx);
    }
    let access = app.control.control_access.as_ref().expect("installed");
    assert_eq!(access.awaiting_screenshot_for_test(), 0);
    assert!(
        !access.screenshot_armed_for_test(),
        "an idle frame asks for no image"
    );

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

    let mut access = app.control.control_access.take().expect("installed");
    access.publish_screenshot_for_test(&mut app, test_screenshot(320, 200));
    access.begin_frame_over_budget_for_test(&mut app, &ctx);
    let (parked, armed) = (
        access.awaiting_screenshot_for_test(),
        access.screenshot_armed_for_test(),
    );
    assert_eq!(parked, 1, "the first capture claimed the frame's image");
    assert!(armed, "the capture still parked asks for the next frame");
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
        assert!(sent.contains(&response.request_id));
        assert!(!answered.contains(&response.request_id), "answered once");
        answered.push(response.request_id.clone());
        let manifest = success_result(&response);
        assert_eq!(
            manifest["screenshot"]["capture_revision"], manifest["capture_revision"],
            "each capture carries its own image, stamped with its own revision"
        );
        let undelivered = serde_json::json!({
            "subject": "screenshot",
            "reason": "frame_not_delivered"
        });
        assert!(
            !manifest["coverage"]["not_captured"]
                .as_array()
                .expect("the coverage lists what is missing")
                .contains(&undelivered),
            "a delivered frame is never reported as undelivered"
        );
    }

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
/// in the popup, each attributed and neither on the other's lane; and it
/// reports every refused agent sound, not only the first of a run, leaving
/// the trader's alarm-failure state alone: that state decides whether the
/// *alarm* toast shows, and an assistant's call is not an alarm.
#[test]
fn the_window_attention_adapter_routes_lanes_and_leaves_the_alarm_state() {
    struct Refusing;
    impl quantick_alerts::delivery::AlertSink for Refusing {
        fn play(&mut self, _cues: &[quantick_strategy::sound::Cue]) -> Result<(), &'static str> {
            Err("no audio output device could be opened")
        }
    }
    let (mut app, _commands) = app_with_history(4);
    let mut access = crate::control::ControlAccess::new();
    let actor = crate::app::control_host::tests::fake::FakeWindow::assistant();
    let toast = serde_json::json!({ "message": "hello" });
    crate::control::invoke_action(&mut app, &mut access, &actor, "notify.toast", toast)
        .expect("a toast within budget is raised");
    assert!(app.surfaces.agent_popup.model_state.pending().is_none());
    let popup = serde_json::json!({ "message": "look at the bid" });
    crate::control::invoke_action(&mut app, &mut access, &actor, "notify.popup", popup)
        .expect("a popup within budget is raised");
    let shown = (app.surfaces.agent_popup.model_state.pending()).expect("the popup is open");
    assert_eq!(
        (shown.message.as_str(), shown.author.as_str()),
        ("look at the bid", "fake assistant (agent)")
    );
    assert_eq!(
        app.surfaces.toast.model_state.message(),
        Some("hello — fake assistant (agent)"),
        "the toast is attributed, and a popup posts nothing to its lane"
    );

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
/// float, dock, park, pop out and return. Each action's rule is
/// `canvas_tests`'; the capsule and pane-menu controls are painted here.
#[test]
fn canvas_actions_drive_through_the_control_plane() {
    use quantick_control_handlers::canvas as wire;
    use quantick_ui_model::{canvas_popovers::Intent as Popover, remove_chart::Intent as Menu};
    let (mut app, _evt, _cmd, _book) = test_app();
    let ctx = egui::Context::default();
    let settle = |app: &mut QuantickApp| {
        for _ in 0..4 {
            run_frame_at(app, &ctx, TEST_WINDOW);
        }
    };
    settle(&mut app);
    let mut seen = std::collections::BTreeSet::new();
    let mut look = |app: &QuantickApp| {
        let scene = observer_scene(app);
        let controls = scene["controls"].as_array().expect("a control list");
        seen.extend(
            (controls.iter())
                .filter_map(|control| control["capability_id"].as_str().map(str::to_owned)),
        );
    };
    let call = |app: &mut QuantickApp, id: &str, input: serde_json::Value| {
        let origin = crate::control::ActionOrigin::Human;
        let out = (app.control_action(id, 1, origin, input))
            .unwrap_or_else(|error| panic!("{id}: {error:?}"));
        settle(app);
        out
    };
    // The pane menu of `slot` open, settled, and its controls looked at.
    let menu = |app: &mut QuantickApp, slot: u32| {
        let tab = app.runtime.tabs.active_id();
        (app.surfaces.remove_chart).update_scoped(tab, Menu::SetMenuOpen(Some(slot)));
        settle(app);
    };
    let open = call(
        &mut app,
        wire::OPEN_WINDOW_MENU_CAPABILITY_ID,
        serde_json::json!({}),
    );
    assert_eq!(open["open"], true, "the window menu reads back open");
    look(&app);
    let layout = serde_json::json!({ "preset_id": "time+flow" });
    let picked = call(&mut app, wire::PICK_LAYOUT_CAPABILITY_ID, layout);
    assert_eq!(picked["preset_id"], "time+flow");
    (app.surfaces.canvas_popovers).update(Popover::SetLayoutOpen(true));
    settle(&mut app);
    look(&app);
    let widget = serde_json::json!({ "widget_id": "timeframe-chart" });
    let added = call(&mut app, wire::ADD_WIDGET_CAPABILITY_ID, widget);
    let slot = added["slot"].as_u64().expect("the added chart's slot") as u32;
    let in_mode = |out: &serde_json::Value, mode: &str| {
        (out["panes"].as_array()).is_some_and(|panes| panes.iter().any(|pane| pane["mode"] == mode))
    };
    assert!(in_mode(&added, "floating"));
    app.surfaces
        .canvas_popovers
        .update(Popover::SetAddOpen(true));
    settle(&mut app);
    look(&app);
    let pane = serde_json::json!({ "slot": slot });
    let edge = serde_json::json!({ "slot": slot, "edge": "left" });
    let docked = call(&mut app, wire::DOCK_CAPABILITY_ID, edge);
    assert_eq!(docked["preset_id"], "time+time+flow");
    let floated = call(&mut app, wire::FLOAT_CAPABILITY_ID, pane.clone());
    assert_eq!(floated["changed"], true);
    look(&app);
    let corner = serde_json::json!({ "slot": slot, "corner": "top_left" });
    assert!(call(&mut app, wire::PARK_CAPABILITY_ID, corner)["panes"].is_array());
    menu(&mut app, slot);
    look(&app);
    let out = call(&mut app, wire::POP_OUT_CAPABILITY_ID, pane.clone());
    assert!(in_mode(&out, "os_window"));
    menu(&mut app, slot);
    look(&app);
    let back = call(&mut app, wire::RETURN_CAPABILITY_ID, pane);
    assert_eq!(back["changed"], true);
    let time = app.active_tab().canvas.state.tree().panes()[0].0;
    let time_pane = serde_json::json!({ "slot": time });
    menu(&mut app, time);
    look(&app);
    call(&mut app, wire::MAXIMIZE_CAPABILITY_ID, time_pane.clone());
    menu(&mut app, time);
    look(&app);
    call(&mut app, wire::RESTORE_CAPABILITY_ID, time_pane.clone());
    let folded = call(&mut app, wire::MINIMIZE_CAPABILITY_ID, time_pane.clone());
    assert_eq!(folded["changed"], true);
    look(&app);
    call(&mut app, wire::RESTORE_CAPABILITY_ID, time_pane);
    menu(&mut app, slot);
    look(&app);
    let confirmed = serde_json::json!({ "slot": slot, "confirm": true });
    assert_eq!(
        call(&mut app, wire::REMOVE_CAPABILITY_ID, confirmed)["changed"],
        true
    );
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
