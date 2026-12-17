//! The single command port every UI surface sends typed commands through.
//!
//! Contract: a UI button or surface sends one [`UiCommand`] into
//! [`UiCommandPort`] in one line; `shell-runtime` executes that command against
//! `control-handlers`. UI crates never link `control-handlers`.
//! Owner: `quantick-ui-model` (command vocabulary and port);
//! `quantick-shell-runtime` (execution).

use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_control::error::ControlError;
use quantick_control_wire::market_palette::MarketPaletteOpenInput;
use quantick_control_wire::windows;
use quantick_session::strategy_desk::DeskSent;
use quantick_session::window_act::WindowAct;
use quantick_workspace::canvas::CanvasCommand;

/// One typed command a UI surface sends to the shell runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum UiCommand {
    /// One window-surface act (dock, toolbox, replay close, legend, settings).
    Window(WindowAct),
    /// Show the market palette on the wire input's query and switch mode.
    ShowMarketPalette(MarketPaletteOpenInput),
    /// One canvas layout, float, dock, remove or widget act on the active tab.
    Canvas(CanvasCommand),
    /// One strategy-desk command sent by hand from the dock rail or window.
    StrategyDesk(DeskSent),
    /// Open the alert manager surface.
    OpenAlerts,
    /// Show one short toast notice on the window.
    ShowToast(String),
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

/// The act a pane's ask stands for, if it is one of these. The settings
/// act opens on the focused pane, so a slot asked from another pane
/// keeps its own side and maps to none.
#[must_use]
pub const fn of_pane_ask(ask: PaneAsk, focused: bool) -> Option<WindowAct> {
    match ask {
        PaneAsk::Discipline => Some(WindowAct::Open(windows::DISCIPLINE)),
        PaneAsk::IndicatorSettings(slot) if focused => Some(WindowAct::OpenIndicatorSettings(slot)),
        _ => None,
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

#[cfg(test)]
#[path = "command_tests.rs"]
mod command_tests;
