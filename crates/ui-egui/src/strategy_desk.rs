//! The Strategies dock tab and the strategy window, painted from
//! `quantick_ui_model::strategy_desk`; a click sends one command through it.

mod rail;
pub(crate) mod window;

use eframe::egui;
use quantick_shell_runtime::strategy_desk as desk;
use quantick_shell_runtime::ui_commands::{UiCommandHost, commands};
use quantick_ui_model::command::{UiCommand, UiCommandPort as _};

use crate::app::control_host::ChromePort;
use crate::dock::DockTab;
pub(crate) use rail::Rail;

/// Send what the tab asked last frame, draw the window and send what it
/// asks; the tab's groups while it is open.
pub(crate) fn settle<H>(host: &mut H, ctx: &egui::Context) -> Option<Rail>
where
    H: UiCommandHost + ChromePort + ?Sized,
{
    if let Some(sent) = rail::take(ctx) {
        _ = commands(host).send(UiCommand::StrategyDesk(sent));
    }
    if let Some(sent) = window::show(host, ctx) {
        _ = commands(host).send(UiCommand::StrategyDesk(sent));
    }
    let open = host.chrome_reads().dock().tab() == Some(DockTab::Strategies);
    open.then(|| Rail(desk::rail(host)))
}
