//! The single command port every UI surface sends typed commands through.
//!
//! Contract: a UI button or surface sends one [`UiCommand`] into
//! [`UiCommandPort`] in one line; `shell-runtime` executes that command against
//! `control-handlers`. Actions go only through this port; `ui-egui` also
//! implements `control-handlers`' ports, the control plane's host side.
//! Owner: `quantick-ui-model` (command vocabulary and port);
//! `quantick-shell-runtime` (execution).

use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_chart_interaction::tool_rail::ToolboxDock;
use quantick_control::error::ControlError;
use quantick_control_wire::market_palette::MarketPaletteOpenInput;
use quantick_control_wire::settings_sections::{DeskAct, SettingsAct};
use quantick_control_wire::strategy_describe::Command as StrategyDescribeCommand;
use quantick_control_wire::window_menu::RowId;
use quantick_control_wire::windows;
use quantick_session::HistoryAct;
use quantick_session::paper::TradeCommand;
use quantick_session::strategy_desk::DeskSent;
use quantick_session::window_act::WindowAct;
use quantick_session::workspace_menu::WorkspaceCommand;
use quantick_stores::ui_state::PanelSection;
use quantick_workspace::canvas::CanvasCommand;
use quantick_workspace::dock::DockTab;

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
    /// Open the alerts window (`alerts.open`).
    OpenAlerts,
    /// Show one short toast notice on the window.
    ShowToast(String),
    /// Apply a layout preset by id to the active tab (`layout.preset.apply`).
    ApplyLayoutPreset(&'static str),
    /// Move a context chart on the active tab (`layout.pane.move`).
    MoveContextChart { from: usize, to: usize },
    /// Execute one desk act (`desk.*` / `settings.open`).
    Desk(DeskAct),
    /// Execute one paper trade command on the active tab's desk (`trade.*`).
    Trade(TradeCommand),
    /// Open an order-flow settings panel section on the active tab (`orderflow.settings.open`).
    OpenOrderFlowPanel(PanelSection),
    /// Send a strategy-describe conversation command (`strategy.describe`).
    DescribeStrategy(StrategyDescribeCommand),
    /// Settle one Settings window row (`settings.set`).
    Settings(SettingsAct),
    /// One workspace row on the active tab, journaled as the trader's hand (`workspace.*`).
    Workspace(WorkspaceCommand),
    /// The History button's press or cancel on the active tab (`feed.history.*`).
    History(HistoryAct),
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

/// The window-surface act a `⋮` menu row stands for, if it is one of these.
#[must_use]
pub const fn window_act_of_row(row: RowId) -> Option<WindowAct> {
    Some(match row {
        RowId::DockSession => WindowAct::OpenDockTab(DockTab::Session),
        RowId::DockPaperTrading => WindowAct::OpenDockTab(DockTab::Trading),
        RowId::DockTrades => WindowAct::OpenDockTab(DockTab::Trades),
        RowId::DockStrategies => WindowAct::OpenDockTab(DockTab::Strategies),
        RowId::ToolbarLeft => WindowAct::SetToolboxDock(ToolboxDock::Left),
        RowId::ToolbarTop => WindowAct::SetToolboxDock(ToolboxDock::Top),
        RowId::ToolbarBottom => WindowAct::SetToolboxDock(ToolboxDock::Bottom),
        RowId::ToolbarHidden => WindowAct::ToggleToolbox,
        RowId::TogglePanels => WindowAct::ToggleDock,
        RowId::CloseReplay => WindowAct::CloseReplay,
        RowId::RevealDesk => WindowAct::RevealDesk,
        RowId::ResetStartupDesk => WindowAct::ResetStartupDesk,
        _ => return None,
    })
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
