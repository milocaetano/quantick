//! Execute typed [`UiCommand`]s from `ui-model` against `control-handlers`.
//!
//! Contract: every UI surface sends one [`UiCommand`] into
//! [`UiCommandPort`]; [`execute`] translates it into the matching
//! `quantick_control_handlers` call over any host implementing
//! [`UiCommandHost`].
//! Owner: `quantick-shell-runtime`.

use quantick_control::error::ControlError;
use quantick_control_handlers::{
    market_palette, market_switch::SwitchHost, window_act::WindowHost,
};
use quantick_ui_model::command::{UiCommand, UiCommandPort};

/// Any host capable of executing UI commands through `control-handlers`.
pub trait UiCommandHost: WindowHost + SwitchHost {}

impl<T: WindowHost + SwitchHost + ?Sized> UiCommandHost for T {}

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
