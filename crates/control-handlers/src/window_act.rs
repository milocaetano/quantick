//! The owner that carries out [`WindowAct`]s: the windows are those of
//! [`quantick_control_wire::windows::WINDOWS`].
//!
//! One owner executes them, lent by the window as the other families' are. Each act
//! answers whether it changed anything.

use crate::lend::Family;
use quantick_session::window_act::WindowAct;

/// The window's surfaces, lent for one call.
pub trait WindowOwner {
    /// Carry out one act. The answer is the act's one fact: the surface
    /// moved, or (`false`) it was already so or had nothing to act on.
    fn act(&mut self, act: WindowAct) -> bool;
    /// Whether `act` would drop what the user typed and has not saved.
    fn drops_edits(&self, _: &WindowAct) -> bool {
        false
    }
}

/// The window-surface family: every call borrows the window's [`WindowOwner`].
pub struct Surfaces;

impl Family for Surfaces {
    type Lent<'a> = Box<dyn WindowOwner + 'a>;
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: WindowOwner + 'a> From<T> for Box<dyn WindowOwner + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
}

#[cfg(test)]
#[path = "window_act_tests.rs"]
mod window_act_tests;
