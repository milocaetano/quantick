//! The window-surface acts the `⋮` menu and its shortcuts ask for: the panels
//! dock, the toolbox, the windows of [`quantick_control_wire::windows::WINDOWS`], the context
//! column, the indicator legend and the desk's files, and the pane asks that
//! stand for one.
//!
//! One owner executes them, lent by the window as `DeskHost` is. The menu
//! reaches it through `MenuCall::Window`, so a click, a shortcut and a call
//! land on the same method. Each act answers whether it changed anything.

use crate::lend::lent_host;
use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_chart_interaction::tool_rail::ToolboxDock;
use quantick_control_wire::window_menu::RowId;
use quantick_control_wire::windows::{self, Window};
use quantick_workspace::dock::DockTab;
use std::path::PathBuf;

/// One thing a menu row or shortcut asks of a window surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowAct {
    /// `dock.toggle`: show or hide the panels dock.
    ToggleDock,
    /// `dock.tab.open`: open this panel.
    OpenDockTab(DockTab),
    /// `toolrail.dock.set`: seat the toolbox on this edge.
    SetToolboxDock(ToolboxDock),
    /// `toolrail.visible.toggle`: show or hide the toolbox.
    ToggleToolbox,
    /// `window.open`: open the window with this id of the windows table.
    Open(&'static str),
    /// `replay.close`: back to the live tape on the active tab.
    CloseReplay,
    /// `indicator.settings.open`: open this slot's settings on the focused pane.
    OpenIndicatorSettings(u64),
    /// Put the context charts away, or bring them back.
    ToggleContextCharts,
    /// Fold the focused pane's indicator legend, or open it back up.
    ToggleLegend,
    /// Reset the startup desk: forget the saved one, standing choices included.
    ResetStartupDesk,
    /// Open this desk file over the live cockpit.
    OpenRecentDesk(PathBuf),
    /// Show the trader where the cockpit is kept.
    RevealDesk,
}

impl WindowAct {
    /// The act that opens the window `id` names, if `windows` holds one.
    #[must_use]
    pub fn open(id: &str, windows: &[Window]) -> Option<Self> {
        windows::find(id, windows).map(|window| Self::Open(window.id))
    }

    /// The act a `⋮` menu row stands for, if it is one of these.
    #[must_use]
    pub const fn of_row(row: RowId) -> Option<Self> {
        Some(match row {
            RowId::DockSession => Self::OpenDockTab(DockTab::Session),
            RowId::DockPaperTrading => Self::OpenDockTab(DockTab::Trading),
            RowId::DockTrades => Self::OpenDockTab(DockTab::Trades),
            RowId::DockStrategies => Self::OpenDockTab(DockTab::Strategies),
            RowId::ToolbarLeft => Self::SetToolboxDock(ToolboxDock::Left),
            RowId::ToolbarTop => Self::SetToolboxDock(ToolboxDock::Top),
            RowId::ToolbarBottom => Self::SetToolboxDock(ToolboxDock::Bottom),
            RowId::ToolbarHidden => Self::ToggleToolbox,
            RowId::TogglePanels => Self::ToggleDock,
            RowId::CloseReplay => Self::CloseReplay,
            RowId::RevealDesk => Self::RevealDesk,
            RowId::ResetStartupDesk => Self::ResetStartupDesk,
            _ => return None,
        })
    }

    /// The act a pane's ask stands for, if it is one of these. The settings
    /// act opens on the focused pane, so a slot asked from another pane
    /// keeps its own side and maps to none.
    #[must_use]
    pub const fn of_pane_ask(ask: PaneAsk, focused: bool) -> Option<Self> {
        match ask {
            PaneAsk::Discipline => Some(Self::Open(windows::DISCIPLINE)),
            PaneAsk::IndicatorSettings(slot) if focused => Some(Self::OpenIndicatorSettings(slot)),
            _ => None,
        }
    }
}

/// The window's surfaces, lent for one call.
pub trait WindowOwner {
    /// Carry out one act. The answer is the act's one fact: the surface
    /// moved, or (`false`) it was already so or had nothing to act on.
    fn act(&mut self, act: WindowAct) -> bool;
}

lent_host! {
    /// The door to the window's [`WindowOwner`].
    pub trait WindowHost {
        /// The owner, borrowed for one call.
        fn surfaces(&mut self) -> Box<dyn WindowOwner + '_>;
    }
    impl From;
}

#[cfg(test)]
#[path = "window_act_tests.rs"]
mod window_act_tests;
