//! The single command port every UI surface sends typed commands through.
//!
//! Contract: a UI button or surface sends one [`UiCommand`] into
//! [`UiCommandPort`] in one line; `shell-runtime` executes that command against
//! `control-handlers`. UI crates never link `control-handlers`.
//! Owner: `quantick-ui-model` (command vocabulary and port);
//! `quantick-shell-runtime` (execution).

use quantick_control::error::ControlError;
use quantick_control_wire::market_palette::MarketPaletteOpenInput;
use quantick_session::window_act::WindowAct;

/// One typed command a UI surface sends to the shell runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiCommand {
    /// One window-surface act (dock, toolbox, replay close, legend, settings).
    Window(WindowAct),
    /// Show the market palette on the wire input's query and switch mode.
    ShowMarketPalette(MarketPaletteOpenInput),
}

impl UiCommand {
    /// Show the market palette in switch mode on the active tab.
    #[must_use]
    pub fn switch_market() -> Self {
        Self::ShowMarketPalette(MarketPaletteOpenInput {
            query: String::new(),
            switch: true,
        })
    }
}

/// The single port UI buttons and surfaces send typed commands into.
pub trait UiCommandPort {
    /// Execute one UI command; returns whether state changed, or a refusal.
    ///
    /// # Errors
    /// Returns any refusal or unavailability reported by the command's owner.
    fn send(&mut self, command: UiCommand) -> Result<bool, ControlError>;
}
