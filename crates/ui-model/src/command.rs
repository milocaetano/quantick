//! The trade command a UI surface sends, and what a pane's ask or a menu row
//! stands for.
//!
//! Contract: a surface sends a trade as one [`UiCommand`] through
//! `shell-runtime`'s `ui_commands::execute`. Every other act is a named call
//! (`quantick_control_wire::command::Invoke`) sent through its `hand_calls`,
//! and takes no variant here.
//! Owner: `quantick-ui-model` (command vocabulary);
//! `quantick-shell-runtime` (execution).

use quantick_chart::pane_header::layer_section;
use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_chart_interaction::tool_rail::ToolboxDock;
use quantick_control_wire::command::Invoke;
use quantick_control_wire::orderflow_settings::{open_by_hand, toggle_by_hand};
use quantick_control_wire::window_menu::RowId;
use quantick_control_wire::windows;
use quantick_session::paper::TradeCommand;
use quantick_session::window_act::WindowAct;
use quantick_workspace::dock::DockTab;

/// The one act a surface sends as a command and not as a named call.
#[derive(Debug, Clone, PartialEq)]
pub enum UiCommand {
    /// Execute one paper trade command on the active tab's desk (`trade.*`).
    Trade(TradeCommand),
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

/// The call an ask for the order-flow panel of tab `tab_id` stands for, if it
/// is one: a layer opens the panel on its section, and the gear or the key
/// closes it when it is `open`. Looking is not enabling, so no layer moves.
#[must_use]
pub fn flow_settings_call(ask: PaneAsk, tab_id: u64, open: bool) -> Option<Invoke> {
    match ask {
        PaneAsk::LayerTab(layer) => Some(open_by_hand(tab_id, layer_section(layer))),
        PaneAsk::ToggleFlowSettings => Some(toggle_by_hand(tab_id, open)),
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

#[cfg(test)]
#[path = "command_tests.rs"]
mod command_tests;
