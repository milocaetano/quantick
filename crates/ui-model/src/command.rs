//! What a pane's ask or a menu row stands for.
//!
//! Contract: every act by hand is a named call
//! (`quantick_control_wire::command::Invoke`), or an act `shell-runtime`'s
//! `hand_calls` turns into one.
//! Owner: `quantick-ui-model`.

use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_chart_interaction::tool_rail::ToolboxDock;
use quantick_control_wire::command::Invoke;
use quantick_control_wire::orderflow_settings::toggle_by_hand;
use quantick_control_wire::window_menu::RowId;
use quantick_control_wire::{drawing_autosave, indicator_guide, windows};
use quantick_session::window_act::WindowAct;
use quantick_workspace::dock::DockTab;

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

/// The call an ask of the pane `(tab_id, pane_id)` stands for, if it is one.
/// Of the tab's order-flow panel: a layer opens it as it was left, its page on
/// top, and the gear or the key closes it when it is `open`. Looking is not
/// enabling, so no layer moves.
#[must_use]
pub fn pane_ask_call(ask: PaneAsk, (tab_id, pane_id): (u64, u64), open: bool) -> Option<Invoke> {
    match ask {
        PaneAsk::IndicatorGuide { slot, enabled } => {
            Some(indicator_guide::set(tab_id, pane_id, slot, enabled))
        }
        PaneAsk::DrawingAutosave(on) => Some(drawing_autosave::set((tab_id, pane_id), on)),
        PaneAsk::LayerTab(_) => Some(toggle_by_hand(tab_id, false)),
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
        _ => return None,
    })
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod command_tests;
