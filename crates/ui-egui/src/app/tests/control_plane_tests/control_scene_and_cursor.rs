use super::*;
use quantick_control_handlers::chart::tab_pane::viewport_snapshot;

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
        let viewport = viewport_snapshot(pane);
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
    assert_eq!(calls, ["feed.reconnect", "feed.reload"]);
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
    let perf = quantick_control_wire::settings_sections::SettingSwitch::PerfReadings;
    app.runtime.switches.set(perf, false);

    let workspace = app.workspace_state().capture_workspace();

    assert_eq!(workspace.tabs.len(), 1);
    let tab = &workspace.tabs[0];
    assert_eq!(
        tab.layout,
        quantick_stores::config::DeclaredLayout::TimeAndFlow
    );
    assert_eq!(tab.split_fraction, Some(0.35));
    assert_eq!(tab.focus, Some(SavedFocus::Flow));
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
    assert_eq!(chrome.dock_tab, Some(SavedDockTab::Trading));
    assert_eq!(chrome.rail_dock, SavedRailDock::Bottom);
    assert!(!chrome.perf_readings);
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
