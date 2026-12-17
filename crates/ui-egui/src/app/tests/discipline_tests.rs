//! The Discipline window reaches the lock from the window: the menu row opens
//! it on the rules the next session starts with, and its Save is the hand's
//! `trade.lock.set`. What an edit decides is `quantick_paper::trading_lock`'s,
//! tested there.

use quantick_paper::trading_lock::{LockMode, Preset};
use serde_json::json;

use super::*;

#[test]
fn the_menu_row_opens_the_window_and_its_save_is_the_hands_named_call() {
    let (mut app, _commands) = app_with_history(4);
    let ctx = egui::Context::default();
    crate::app::menu_bar::apply_menu_command_on(
        &mut app,
        &ctx,
        crate::app::menu_bar::MenuCommand::window(quantick_session::window_act::WindowAct::Open(
            "discipline",
        )),
    );
    run_frame(&mut app, &ctx);
    assert!(
        app.chrome.discipline.is_some(),
        "the row opens it with every rule off"
    );

    // A frame hands every tab's account the lock.
    app.runtime.drain_tabs(&app.config);
    let standard = Preset::Standard.rules(LockMode::Refuse);
    let origin = quantick_control_handlers::local_invoke::ActionOrigin::Human;
    let answer = app
        .control_action("trade.lock.set", 1, origin, json!({ "rules": standard }))
        .expect("the hand holds the trader's grant");
    assert_eq!(answer["edit_takes_effect"], "today", "{answer}");
    let report = app.runtime.lock.handle.report();
    assert_eq!(report.rules, standard, "a quiet day takes the edit today");
}
