//! Which [`WindowAct`] a `⋮` menu row or a pane's ask stands for, and the
//! owner that carries the acts out: the windows are those of
//! [`quantick_control_wire::windows::WINDOWS`].
//!
//! One owner executes them, lent by the window as `DeskHost` is. The menu
//! reaches it through `MenuCall::Window`, so a click, a shortcut and a call
//! land on the same method. Each act answers whether it changed anything.

use crate::lend::lent_host;
use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_control_wire::windows;
use quantick_session::window_act::WindowAct;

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
