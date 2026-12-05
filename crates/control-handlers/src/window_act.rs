//! The window-surface acts the `⋮` menu and its shortcuts ask for: the panels
//! dock, the toolbox, the replay browser, the context column, the indicator
//! legend and the desk's files, and the pane asks that stand for one.
//!
//! One owner executes them, lent by the window as `DeskHost` is. The menu
//! reaches it through `MenuCall::Window`, so a click, a shortcut and a call
//! land on the same method. Each act answers whether it changed anything.

use crate::lend::WorkspaceLender;
use crate::wire::window_menu::RowId;
use quantick_chart_interaction::pane_ask::PaneAsk;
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
    /// `replay.browser.open`.
    OpenReplayBrowser,
    /// `replay.format_help.open`.
    OpenReplayFormatHelp,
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
    /// `trade.lock.rules.edit`: the Discipline window, on the rules the next
    /// session starts with, even while every rule is off.
    OpenDiscipline,
}

impl WindowAct {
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
            RowId::MarketReplay => Self::OpenReplayBrowser,
            RowId::CloseReplay => Self::CloseReplay,
            RowId::RevealDesk => Self::RevealDesk,
            RowId::ResetStartupDesk => Self::ResetStartupDesk,
            RowId::ReplayFileFormat => Self::OpenReplayFormatHelp,
            RowId::Discipline => Self::OpenDiscipline,
            _ => return None,
        })
    }

    /// The act a pane's ask stands for, if it is one of these. The settings
    /// act opens on the focused pane, so a slot asked from another pane
    /// keeps its own side and maps to none.
    #[must_use]
    pub const fn of_pane_ask(ask: PaneAsk, focused: bool) -> Option<Self> {
        match ask {
            PaneAsk::Discipline => Some(Self::OpenDiscipline),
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

/// The door to the window's [`WindowOwner`].
pub trait WindowHost {
    /// The owner, borrowed for one call.
    fn surfaces(&mut self) -> Box<dyn WindowOwner + '_>;
}

/// Every window that lends its calls lends its surfaces.
impl<H: WorkspaceLender + ?Sized> WindowHost for H
where
    for<'a> H::Calls<'a>: Into<Box<dyn WindowOwner + 'a>>,
{
    fn surfaces(&mut self) -> Box<dyn WindowOwner + '_> {
        self.calls().into()
    }
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: WindowOwner + 'a> From<T> for Box<dyn WindowOwner + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_surface_row_maps_to_its_act_and_the_rest_to_none() {
        let rows = [
            (
                RowId::DockTrades,
                Some(WindowAct::OpenDockTab(DockTab::Trades)),
            ),
            (
                RowId::ToolbarBottom,
                Some(WindowAct::SetToolboxDock(ToolboxDock::Bottom)),
            ),
            (RowId::ToolbarHidden, Some(WindowAct::ToggleToolbox)),
            (RowId::TogglePanels, Some(WindowAct::ToggleDock)),
            (RowId::CloseReplay, Some(WindowAct::CloseReplay)),
            (RowId::ResetStartupDesk, Some(WindowAct::ResetStartupDesk)),
            (RowId::Discipline, Some(WindowAct::OpenDiscipline)),
            (RowId::Settings, None),
            (RowId::SaveDesk, None),
        ];
        for (row, act) in rows {
            assert_eq!(WindowAct::of_row(row), act, "row {row:?}");
        }
    }

    #[test]
    fn a_pane_ask_maps_to_its_act_only_where_the_act_means_that_pane() {
        let rows = [
            (PaneAsk::Discipline, true, Some(WindowAct::OpenDiscipline)),
            (PaneAsk::Discipline, false, Some(WindowAct::OpenDiscipline)),
            (
                PaneAsk::IndicatorSettings(7),
                true,
                Some(WindowAct::OpenIndicatorSettings(7)),
            ),
            (PaneAsk::IndicatorSettings(7), false, None),
            (PaneAsk::HideIndicator(7), true, None),
            (PaneAsk::FootprintSettings, true, None),
        ];
        for (ask, focused, act) in rows {
            assert_eq!(
                WindowAct::of_pane_ask(ask, focused),
                act,
                "{ask:?}, focused {focused}"
            );
        }
    }
}
