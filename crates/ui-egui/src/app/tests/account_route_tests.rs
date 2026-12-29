//! The account route reaches its owner from the window: the toolbar notice
//! and a named call. What each decides is `quantick_paper::route`'s, tested
//! there.

use serde_json::json;

use super::*;
use crate::event_test_support::{pointer_button, secondary_button};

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
    assert!(app.runtime.broker.sheet().expect("offered").open);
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
        let mut controls = crate::control::scene_snapshot(app).controls.into_iter();
        let tab = controls.find(|control| control.control_id == "dock.tab.trading");
        tab.expect("the dock lists its Trading tab").label
    };
    app.runtime.route(&app.config).frame();
    assert_eq!(trading_label(&app), quantick_paper::route::SIM_TITLE);

    // The staged REAL scene a capture launches, over a fake bridge.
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

fn trading_panel(size: egui::Vec2) -> AppHarness {
    let (mut app, _commands) = app_with_history(4);
    let trading = quantick_workspace::dock::DockTab::Trading;
    (app.surfaces.dock).update(quantick_ui_model::dock::Intent::OpenTab(trading));
    app_harness(app, size)
}

fn press_kill(h: &mut AppHarness) {
    let keys = egui::Modifiers::CTRL | egui::Modifiers::SHIFT | egui::Modifiers::COMMAND;
    h.key_press_modifiers(keys, egui::Key::K);
}

#[test]
fn the_kill_switch_is_said_at_every_width_and_moves_neither_the_chart_nor_buy_and_sell() {
    let mut h = trading_panel(egui::vec2(360.0, 760.0));
    let at = |h: &mut AppHarness, width: f32| {
        h.set_size(egui::vec2(width, 760.0));
        h.run_steps(3);
        let mut panel_pair = painted_texts_at(h.output());
        panel_pair.retain(|(text, at)| matches!(&**text, "BUY 1" | "SELL 1") && at.y > 80.0);
        (layout_foot(h, PaneSide::Flow).rect, panel_pair)
    };
    let widths = [360.0, 580.0, 700.0, 1140.0, 1500.0]; // Ascending: the panel keeps a narrow width.
    let before = widths.map(|width| at(&mut h, width));
    press_kill(&mut h);
    for (width, before) in widths.into_iter().zip(before) {
        assert_eq!(at(&mut h, width), before, "nothing moves at {width}");
        let texts = painted_text(h.output()).concat();
        assert_eq!(texts.matches("ill switch on").count(), 2, "{width}");
        assert!(texts.contains("KILL SWITCH") || width < 700.0, "{width}");
    }
}

#[test]
fn only_a_left_button_pressed_and_kept_on_the_row_in_front_clears_the_kill_switch() {
    let mut h = trading_panel(egui::vec2(1500.0, 760.0));
    let mut now_ms = 1_798_400_000_000_i64;
    // The events, frames for longer than the hold, then where the row is.
    let mut after = |h: &mut AppHarness, events: &[egui::Event]| {
        events.iter().for_each(|event| h.event(event.clone()));
        for _ in 0..80 {
            now_ms += 16;
            let clock = (Instant::now(), now_ms);
            (h.ctx).data_mut(|data| data.insert_temp(settled_frame::frame_clock_id(), clock));
            h.step();
        }
        let mut texts = painted_texts_at(h.output()).into_iter();
        Some(texts.find(|(text, _)| text.contains("Hold to clear"))?.1)
    };
    press_kill(&mut h);
    let at = after(&mut h, &[]).expect("under the red line") + egui::vec2(12.0, 6.0);
    let (down, up) = (pointer_button(at, true), pointer_button(at, false));
    let [aside, back] = [60.0, 0.0].map(|y| egui::Event::PointerMoved(at - egui::vec2(0.0, y)));
    after(&mut h, std::slice::from_ref(&back));
    for (front, events) in [
        (true, vec![down.clone(), up.clone()]),
        (true, vec![down.clone(), aside.clone(), back.clone()]),
        (false, vec![down.clone()]),
        (true, vec![secondary_button(at, true)]),
    ] {
        h.input_mut().focused = front;
        assert!(after(&mut h, &events).is_some(), "{front} {events:?}");
        h.input_mut().focused = true;
        after(&mut h, std::slice::from_ref(&up));
    }
    let beside = pointer_button(at - egui::vec2(0.0, 60.0), true);
    h.input_mut().events.extend([aside, beside, back]);
    assert!(
        after(&mut h, &[]).is_some(),
        "dragged onto it within a frame"
    );
    after(&mut h, &[up]);
    assert_eq!(after(&mut h, &[down]), None, "held, it clears");
    press_kill(&mut h);
    assert!(after(&mut h, &[]).is_some(), "down before the row came");
}
