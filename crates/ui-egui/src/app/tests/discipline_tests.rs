//! The Discipline window reaches the lock from the window: the menu row opens
//! it on the rules the next session starts with, and its Lock now and Save
//! are the hand's `trade.lock.lock_now` and `trade.lock.set`. What an edit
//! decides is `quantick_paper::trading_lock`'s, tested there.

use quantick_paper::trading_lock::{LockMode, Preset};
use quantick_shell_runtime::hand_calls::Hand as _;

use super::*;

#[test]
fn the_menu_row_opens_the_window_and_its_lock_now_and_save_are_the_hands_named_calls() {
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
    let save = quantick_control_handlers::trade_lock::set_rules(standard);
    app.as_window().invoke(save).expect("the trader's grant");
    app.chrome.discipline.as_mut().expect("open").lock_now = true;
    run_frame(&mut app, &ctx);
    let report = app.runtime.lock.handle.report();
    assert!(report.routes.iter().any(|row| row.manual), "locked");
}
