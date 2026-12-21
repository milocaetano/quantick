use super::*;
use quantick_control_handlers::chart::tab_pane::viewport_snapshot;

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

/// The replay bar's clicks run their calls as the trader's hand: a control
/// reaches the tab's transport, and Close takes the tab back to live.
#[test]
fn the_replay_bar_sends_its_clicks_through_their_calls() {
    use crate::replay_view::ReplayAction;
    let (mut app, _events, mut cmd_rx, _book) = test_app();
    let dir = crate::scratch::ScratchDir::new("replay-bar-calls");
    let link = replay_test_support::detached_link(recording_at(&dir));
    crate::shell::play_detached(app.active_tab_mut(), link);
    while cmd_rx.try_recv().is_ok() {}
    app.settle_replay_browser(Some(ReplayAction::Control(ReplayControl::Pause)));
    assert!(
        matches!(
            cmd_rx.try_recv(),
            Ok(FeedCommand::Replay(ReplayControl::Pause))
        ),
        "the pause reached the transport"
    );
    app.settle_replay_browser(Some(ReplayAction::Close));
    assert!(
        app.active_tab().link.replay.is_none(),
        "the tab is live again"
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
    let flow_before = viewport_snapshot(&app.active_tab().flow_pane);
    let candles_before = viewport_snapshot(&app.active_tab().time_panes[0]);
    let tape_before = app.active_tab().tape().cached_config().clone();

    app.chrome.harness.arm_candle_width(40.0);
    app.chrome.harness.arm_pan_px(-160.0);
    app.chrome
        .harness
        .apply_scripted_view(&mut app.runtime.tabs);

    let candles_after = viewport_snapshot(&app.active_tab().time_panes[0]);
    assert_eq!(candles_after.pixels_per_bar.as_str(), "40");
    assert!(!candles_after.follows_live);
    assert_ne!(candles_after.right_edge_bar, candles_before.right_edge_bar);
    assert_eq!(
        viewport_snapshot(&app.active_tab().flow_pane),
        flow_before,
        "candle hooks cannot alter the right tape viewport"
    );
    assert_eq!(app.active_tab().tape().cached_config(), &tape_before);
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
    access.begin_frame_over_budget_for_test(&mut app, &|| ctx.request_repaint());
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

/// C19: every canvas action runs through the control plane with a readable
/// result, and the observer scene names a control that operates it: the
/// window menu, a layout, minimize, maximize, restore, remove, add widget,
/// float, dock, park, pop out and return. Each action's rule is
/// `canvas_tests`'; the capsule and pane-menu controls are painted here.
#[test]
fn canvas_actions_drive_through_the_control_plane() {
    use quantick_control_wire::canvas as wire;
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
        let origin = quantick_control_wire::local_invoke::ActionOrigin::Human;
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
