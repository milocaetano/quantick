//! A minimised window: eframe calls `App::logic` alone, with no egui pass, so
//! everything here goes through that one door and never through a paint.
use super::super::native_windows::viewport;
use super::alerts_native_tests::{Sounds, command, ready, spec};
use super::*;
use eframe::App as _;
use quantick_control::wire::WireU64;
use quantick_control_handlers::market_windows::NativeWindowHost as _;
use quantick_control_wire::native_window::{WindowInput, WindowState};
use quantick_paper::trading_lock::LockRules;
use quantick_shell_runtime::hand_calls::Hand as _;
use quantick_workspace::arrangement::TabId;
use quantick_workspace::arrangement::windows::{TransferTarget, WindowId};
use std::{cell::RefCell, rc::Rc};

/// What eframe does on each wake while every window is minimised, the
/// `closed` ones asked to close: the commands the app gave each window.
fn hidden_windows(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    closed: &[WindowId],
) -> egui::OrderedViewportIdMap<Vec<egui::ViewportCommand>> {
    let mut input = egui::RawInput::default();
    for window in app.runtime.tabs.windows().windows() {
        let info = input.viewports.entry(viewport(window.id)).or_default();
        info.minimized = Some(true);
        if closed.contains(&window.id) {
            info.events.push(egui::ViewportEvent::Close);
        }
    }
    let mut frame = eframe::Frame::_new_kittest();
    ctx.run_logic(&input, |ctx| app.logic(ctx, &mut frame))
        .viewport_commands
}

/// The same for an app of one window.
pub(super) fn hidden_tick(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    close: bool,
) -> Vec<egui::ViewportCommand> {
    let closed = [WindowId::ROOT];
    let mut commands = hidden_windows(app, ctx, if close { &closed } else { &[] });
    commands.remove(&egui::ViewportId::ROOT).unwrap_or_default()
}

fn priced(id: u64, price: i64) -> quantick_engine::Trade {
    quantick_engine::Trade {
        price: Decimal::from(price),
        ..trade(id)
    }
}

#[test]
fn a_live_print_reaches_the_bars_and_the_next_tick_is_asked_for() {
    let ctx = egui::Context::default();
    let (mut app, events, _commands, _book) = test_app();
    ready(&mut app);
    run_frame(&mut app, &ctx);
    let bars = app.active_tab().flow_pane.series.state.bars().len();
    let (asked, asks) = std::sync::mpsc::channel();
    ctx.set_request_repaint_callback(move |info| asked.send(info.delay).unwrap());
    for id in 1..=3 {
        events.try_send(FeedEvent::Live(trade(id))).unwrap();
        let _ = hidden_tick(&mut app, &ctx, false);
        assert_eq!(app.active_tab().link.live_trades, id);
        assert!(asks.try_iter().count() > 0, "tick {id} asks for the next");
    }
    assert!(app.active_tab().flow_pane.series.state.bars().len() > bars);
}

#[test]
fn a_paper_stop_fills_and_the_daily_loss_flattens() {
    for lock in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, events, _commands, _book) = test_app();
        app.runtime.drain_tabs(&app.config);
        let mut rules = LockRules::default();
        rules.daily_loss.enabled = lock;
        let save = quantick_control_handlers::trade_lock::set_rules(rules);
        app.as_window().invoke(save).expect("the trader's grant");
        let history = FeedEvent::Backfilled(vec![priced(1, 10_000)]);
        events.try_send(history).unwrap();
        run_frame(&mut app, &ctx);
        app.apply_toolbar_action(ToolbarAction::PaperBuy);
        events.try_send(FeedEvent::Live(priced(2, 10_000))).unwrap();
        run_frame(&mut app, &ctx);
        let paper = &mut app.active_tab_mut().paper;
        assert!(paper.position_summary().is_some());
        if !lock {
            let level = Some(Decimal::from(9_900));
            paper.send(quantick_session::paper_command::TradeCommand::protect_leg(
                true, level,
            ));
        }
        for id in 3..=5 {
            events.try_send(FeedEvent::Live(priced(id, 1_000))).unwrap();
            let _ = hidden_tick(&mut app, &ctx, false);
        }
        assert!(app.active_tab().paper.position_summary().is_none());
        let report = app.runtime.lock.handle.report();
        assert_eq!(
            report.routes.iter().any(|row| row.auto_flattened.is_some()),
            lock
        );
    }
}

#[test]
fn an_alert_is_delivered_by_the_next_tick_and_only_once() {
    let ctx = egui::Context::default();
    let (mut app, events, _commands, _book) = test_app();
    ready(&mut app);
    events
        .try_send(FeedEvent::Backfilled(vec![trade(1)]))
        .unwrap();
    run_frame(&mut app, &ctx);
    let rule = spec(&app);
    command(&mut app, quantick_alerts::AlertCommand::Create(rule)).unwrap();
    let sounds = Rc::new(RefCell::new(Vec::new()));
    app.audio.alerts = Box::new(Sounds(sounds.clone()));
    for id in 2..=3 {
        events.try_send(FeedEvent::Live(priced(id, 102))).unwrap();
    }
    let _ = hidden_tick(&mut app, &ctx, false);
    let _ = hidden_tick(&mut app, &ctx, false);
    let heard = sounds.borrow().len();
    assert!(heard > 0, "heard while nothing painted");
    run_frame(&mut app, &ctx);
    assert!(!app.presentation.native.unpainted, "a paint settles it");
    run_frame(&mut app, &ctx);
    assert_eq!(sounds.borrow().len(), heard, "never again, painted or not");
}

#[test]
fn a_minimised_child_window_is_seen_restored_and_closed() {
    let ctx = egui::Context::default();
    let (mut app, _, _, _) = test_app();
    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let tab = TabId(app.runtime.tabs.id_at(1));
    let moved = (app.runtime.tabs).transfer_tab(tab, TransferTarget::NewWindow, 0);
    let child = moved.expect("its own window").destination;
    run_frame(&mut app, &ctx);
    hidden_windows(&mut app, &ctx, &[]);
    hidden_windows(&mut app, &ctx, &[]);
    let windows = app.market_windows().windows;
    let mut seen = windows.iter().flat_map(|window| &window.observed);
    assert!(seen.all(|seen| seen.minimized == Some(true)));

    let request = WindowInput {
        window_id: Some(WireU64::new(child.0)),
        state: WindowState::Normal,
    };
    app.request_targeted_native_window(request).expect("taken");
    let told = hidden_windows(&mut app, &ctx, &[]);
    assert!(told[&viewport(child)].contains(&egui::ViewportCommand::Minimized(false)));

    let told = hidden_windows(&mut app, &ctx, &[child]);
    assert!(told[&viewport(child)].contains(&egui::ViewportCommand::Visible(false)));
    assert_eq!(app.runtime.tabs.windows().windows().len(), 1);
}
