//! The account route reaches its owner from the window: the toolbar notice
//! and a named call. What each decides is `quantick_paper::route`'s, tested
//! there.

use serde_json::json;

use super::*;

/// Broker routes on, on an ephemeral port, launching no bridge process.
fn with_broker_routes(app: &mut QuantickApp) {
    let mt5 = &mut app.config.broker.metatrader;
    mt5.enabled = true;
    mt5.exec_port = 0;
    mt5.exec_bridge_command = Vec::new();
    // The session reads the config once, as the window builds it.
    app.runtime.reopen_broker(&app.config);
}

#[test]
fn the_toolbar_notice_opens_the_account_list_and_builds_the_venue() {
    let (mut app, _commands) = app_with_history(4);
    with_broker_routes(&mut app);
    app.apply_toolbar_action(crate::toolbar::ToolbarAction::OpenAccountList);
    let sheet = app
        .runtime
        .broker
        .sheet()
        .expect("broker routes are offered");
    assert!(sheet.open);
    assert!(app.runtime.broker.has_venue());
}

#[test]
fn a_named_route_call_reaches_the_route() {
    let (mut app, _commands) = app_with_history(4);
    with_broker_routes(&mut app);
    let origin = quantick_control_wire::local_invoke::ActionOrigin::Human;
    let read = app
        .control_action("trade.account.read", 1, origin, json!({}))
        .expect("the read dispatches");
    assert_eq!(read["route"], "sim");
    assert_eq!(read["broker_enabled"], true);
}

#[test]
fn the_scene_names_the_trading_tab_with_the_route_the_panel_paints() {
    let (mut app, _commands) = app_with_history(4);
    with_broker_routes(&mut app);
    let trading_label = |app: &QuantickApp| {
        crate::control::scene_snapshot(app)
            .controls
            .iter()
            .find(|control| control.control_id == "dock.tab.trading")
            .map(|control| control.label.clone())
            .expect("the dock lists its Trading tab")
    };
    app.runtime.route(&app.config).frame();
    assert_eq!(trading_label(&app), quantick_paper::route::SIM_TITLE);

    // The staged REAL scene a capture launches: armed as the trader would,
    // over a fake bridge, the chart's tape standing in for a live one.
    quantick_feed::hooks::captured::set_on_this_thread(Some(&[("QUANTICK_ACCOUNT_ROUTE", "real")]));
    app.runtime.reopen_broker(&app.config);
    for _ in 0..3 {
        app.runtime.route(&app.config).frame();
    }
    quantick_feed::hooks::captured::set_on_this_thread(None);
    let painted = app.runtime.broker.sheet().expect("a broker route is shown");
    assert_eq!(painted.title, "TRADING · REAL");
    assert_eq!(trading_label(&app), painted.title);
}

#[test]
fn the_kill_switch_is_said_at_every_width_and_moves_neither_the_chart_nor_buy_and_sell() {
    let (mut app, _commands) = app_with_history(4);
    let trading = quantick_workspace::dock::DockTab::Trading;
    (app.surfaces.dock).update(quantick_ui_model::dock::Intent::OpenTab(trading));
    let mut h = app_harness(app, egui::vec2(360.0, 760.0));
    let at = |h: &mut AppHarness, width: f32| {
        h.set_size(egui::vec2(width, 760.0));
        h.run_steps(3);
        let mut panel_pair = painted_texts_at(h.output());
        panel_pair.retain(|(text, at)| matches!(&**text, "BUY 1" | "SELL 1") && at.y > 80.0);
        (layout_foot(h, PaneSide::Flow).rect, panel_pair)
    };
    let widths = [360.0, 580.0, 700.0, 1140.0, 1500.0]; // Ascending: the panel keeps a narrow width.
    let before = widths.map(|width| at(&mut h, width));
    let keys = egui::Modifiers::CTRL | egui::Modifiers::SHIFT | egui::Modifiers::COMMAND;
    h.key_press_modifiers(keys, egui::Key::K);
    for (width, before) in widths.into_iter().zip(before) {
        assert_eq!(at(&mut h, width), before, "nothing moves at {width}");
        let texts = painted_text(h.output()).join("\n");
        assert!(texts.contains("kill switch on"), "status line at {width}");
        assert!(texts.contains("Kill switch on: orders"), "panel at {width}");
        assert!(texts.contains("KILL SWITCH") || width < 700.0, "{width}");
    }
}
