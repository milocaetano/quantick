//! The window-surface acts the `⋮` menu, its shortcuts, the toolbar and a
//! pane's asks name: the panels dock, the toolbox, a window by its id, the
//! context column, the indicator legend and the desk's files.
//!
//! The window carries each act out through one owner, so a click, a shortcut
//! and a control call land on the same method.

use quantick_chart_interaction::tool_rail::ToolboxDock;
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
    /// `widget.close`: close the widget pane with this id, without a journal.
    CloseWidget(String),
    /// Fetch one more span of older venue candles on the active tab.
    LoadOlderCandles,
    /// `annotate.magnet.set`: turn the rail magnet on or off, without a journal.
    SetRailMagnet(bool),
}
