//! The Strategies dock tab and the strategy window, painted from
//! `quantick_ui_model::strategy_desk`; a click sends one command through it.

mod lock_inputs;
mod rail;
pub(crate) mod window;

use eframe::egui;
use quantick_session::window_act::WindowAct;
use quantick_shell_runtime::hand_calls::{self, StrategyHand};
use quantick_shell_runtime::lock_inputs as locks;
use quantick_shell_runtime::strategy_desk as desk;

pub(crate) use rail::Rail;

/// Send what the tab asked last frame, draw the window and send what it
/// asks; the tab's groups while it is open.
pub(crate) fn settle<H: StrategyHand + ?Sized>(
    dock_tab: Option<crate::dock::DockTab>,
    host: &mut H,
    ctx: &egui::Context,
) -> Option<Rail> {
    if let Some(sent) = rail::take(ctx) {
        hand_calls::strategy_desk(host, sent);
    }
    if let Some(sent) = window::show(host, ctx) {
        hand_calls::strategy_desk(host, sent);
    }
    if let Some(script) = rail::take(ctx) {
        _ = hand_calls::window_act(host, WindowAct::OpenLockInputs(script));
    }
    lock_inputs::show(host, ctx);
    (dock_tab == Some(crate::dock::DockTab::Strategies))
        .then(|| Rail(desk::rail(host), locks::rows(host)))
}
