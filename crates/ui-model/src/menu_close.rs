//! When an open menu closes on the pointer: egui 0.29's rule, which the
//! desktop keeps on egui 0.38.
//!
//! A gesture closes the menu when its press began while the menu was already
//! open, outside the menu and every submenu it opened, and the press is then
//! released as a click or turns into a drag. 0.38's own close-on-click-outside
//! waits for a whole click, so a drag begun on the chart left the menu open. A
//! press inside never closes it, so a menu of toggles survives each tick.

/// What the gesture has become on this pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    /// Pressed, or released, without becoming a click or a drag yet.
    Held,
    Click,
    Drag,
}

impl Gesture {
    /// The gesture of a pointer that `clicked` this pass, or is `dragging`.
    pub fn of(clicked: bool, dragging: bool) -> Self {
        match (clicked, dragging) {
            (true, _) => Self::Click,
            (false, true) => Self::Drag,
            (false, false) => Self::Held,
        }
    }
}

/// Whether the press under way landed outside the menu, kept across the
/// passes a menu shows: the submenu it landed on may close before it ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MenuPress {
    outside: bool,
}

impl MenuPress {
    /// Fold one pass of the pointer against the shown menu; returns whether
    /// it closes on it. `was_open`: the menu was open before this pass, so the
    /// press that opened it does not count; `reopened`: this pass reopened it
    /// (a second right-click moves a context menu), so it counts as not yet
    /// open and the press that moved it is dropped; `pressed`: on a press this pass,
    /// whether it landed outside the menu and its submenus; `down`: a button
    /// is still down after it. The press is forgotten once its gesture ends
    /// or closes the menu.
    pub fn pass(
        &mut self,
        was_open: bool,
        reopened: bool,
        pressed: Option<bool>,
        down: bool,
        gesture: Gesture,
    ) -> bool {
        let outside = was_open && !reopened && pressed.unwrap_or(self.outside);
        let closes = outside && gesture != Gesture::Held;
        self.outside = outside && down && !closes;
        closes
    }
}

#[cfg(test)]
#[path = "menu_close_tests.rs"]
mod menu_close_tests;
