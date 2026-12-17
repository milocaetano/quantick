//! The owner that carries out [`WindowAct`]s: the windows are those of
//! [`quantick_control_wire::windows::WINDOWS`].
//!
//! One owner executes them, lent by the window as `DeskHost` is. Each act
//! answers whether it changed anything.

use crate::lend::lent_host;
use quantick_session::window_act::WindowAct;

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
