//! Execute typed [`UiCommand`]s from `ui-model` against `control-handlers`.
//!
//! Contract: every UI surface sends one [`UiCommand`] into
//! [`UiCommandPort`]; [`execute`] translates it into the matching
//! `quantick_control_handlers` call over any host implementing
//! [`UiCommandHost`].
//! Owner: `quantick-shell-runtime`.

use quantick_control::error::ControlError;
use quantick_control_handlers::{
    alerts::AlertsHost, desk, desk::DeskHost, layout::LayoutHost, market_palette,
    market_switch::SwitchHost, orderflow_settings::OrderflowSettingsHost,
    strategy_describe::StrategyDescribeHost, trade::PaperHost, window_act::WindowHost,
};
use quantick_ui_model::command::{UiCommand, UiCommandPort};

/// Any host capable of executing UI commands through `control-handlers`.
pub trait UiCommandHost:
    WindowHost
    + SwitchHost
    + AlertsHost
    + LayoutHost
    + DeskHost
    + PaperHost
    + OrderflowSettingsHost
    + StrategyDescribeHost
{
}

impl<
    T: WindowHost
        + SwitchHost
        + AlertsHost
        + LayoutHost
        + DeskHost
        + PaperHost
        + OrderflowSettingsHost
        + StrategyDescribeHost
        + ?Sized,
> UiCommandHost for T
{
}

/// Execute one [`UiCommand`] against `control-handlers` over `host`.
///
/// # Errors
/// Returns any refusal or unavailability reported by the underlying handler.
pub fn execute<H: UiCommandHost + ?Sized>(
    host: &mut H,
    command: UiCommand,
) -> Result<bool, ControlError> {
    match command {
        UiCommand::Window(act) => Ok(host.surfaces().act(act)),
        UiCommand::ShowMarketPalette(input) => {
            market_palette::show(host, &input.query, input.switch)?;
            Ok(true)
        }
        UiCommand::OpenAlerts => {
            host.alerts()
                .alert_open()
                .map_err(|error| ControlError::invalid_request(error.words()))?;
            Ok(true)
        }
        UiCommand::ApplyLayoutPreset(id) => {
            let preset = quantick_workspace::canvas::preset(id).ok_or_else(|| {
                ControlError::invalid_request(format!("unknown layout preset: {id}"))
            })?;
            let index = host.active_tab_index();
            let changed = host
                .layout()
                .layout_tab(index)
                .is_some_and(|tab| tab.pick_preset(preset));
            Ok(changed)
        }
        UiCommand::MoveContextChart { from, to } => {
            let tab = host.tab_id_at(host.active_tab_index());
            Ok(host.layout().move_context_pane(tab, from, to))
        }
        UiCommand::Desk(act) => {
            let mut desk = host.desk().ok_or_else(desk::unavailable)?;
            Ok(desk.act(act))
        }
        UiCommand::Trade(command) => {
            let mut paper = host.paper();
            let Some(desk) = paper.active_desk_mut() else {
                return Ok(false);
            };
            Ok(!desk.execute(command).events.is_empty())
        }
        UiCommand::OpenOrderFlowPanel(section) => {
            let tab = host.tab_id_at(host.active_tab_index());
            host.panel_owner().panel_seat(tab)?.open(Some(section))
        }
        UiCommand::DescribeStrategy(command) => {
            host.describe(command)?;
            Ok(true)
        }
        UiCommand::Settings(act) => {
            let mut desk = host.desk().ok_or_else(desk::unavailable)?;
            desk.settle(act)?;
            Ok(true)
        }
    }
}

/// Adapts any [`UiCommandHost`] into a [`UiCommandPort`].
pub struct CommandExecutor<'a, H: UiCommandHost + ?Sized>(pub &'a mut H);

/// Borrow `host` as a [`UiCommandPort`].
pub fn commands<H: UiCommandHost + ?Sized>(host: &mut H) -> CommandExecutor<'_, H> {
    CommandExecutor(host)
}

impl<H: UiCommandHost + ?Sized> UiCommandPort for CommandExecutor<'_, H> {
    fn send(&mut self, command: UiCommand) -> Result<bool, ControlError> {
        execute(self.0, command)
    }
}

#[cfg(test)]
#[path = "ui_commands_tests.rs"]
mod ui_commands_tests;
