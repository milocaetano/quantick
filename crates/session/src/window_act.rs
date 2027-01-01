//! The window-surface acts the `⋮` menu, its shortcuts, the toolbar and a
//! pane's asks name: the panels dock, the toolbox, a window by its id and the
//! indicator legend. Each has a named call.
//!
//! The window carries each act out through one owner, so a click, a shortcut
//! and a control call land on the same method.

use quantick_chart_interaction::tool_rail::ToolboxDock;
use quantick_workspace::dock::{DockTab, TicketSection};

/// One thing a menu row or shortcut asks of a window surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowAct {
    /// `dock.toggle`: show or hide the panels dock.
    ToggleDock,
    /// `dock.tab.open`: open this panel.
    OpenDockTab(DockTab),
    /// `dock.tab.open` with a section: the Trading panel with this row open,
    /// or every row closed.
    OpenTicket(Option<TicketSection>),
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
    /// Fold the focused pane's indicator legend, or open it back up.
    ToggleLegend,
}
