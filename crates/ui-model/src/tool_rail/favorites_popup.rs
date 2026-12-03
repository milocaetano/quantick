//! The Ctrl favorites popup: the rail's starred tools beside the pointer
//! while Ctrl is held alone, so a pinned tool is one click away from where
//! the eye already is.
//!
//! Contract: the host reports one [`PopupInput`] a frame and paints the
//! popup while [`FavoritesPopup::Open`]; every decision — when it opens,
//! what closes it — lives here. The host's clock is told, never read.

/// How long Ctrl must be held alone before the popup opens, so a Ctrl chord
/// typed at speed (Ctrl+Z, Ctrl+wheel) never flashes it.
pub const POPUP_HOLD_S: f64 = 0.2;

/// What the host read this frame for the popup.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct PopupInput {
    /// Ctrl (or Cmd) is down with no other modifier, and no text field has
    /// the keyboard.
    pub ctrl_alone: bool,
    /// A key press, scroll or zoom this frame: Ctrl is part of a chord.
    pub chord: bool,
    /// A pointer press this frame outside the open popup.
    pub pressed_outside: bool,
    /// The pointer rests over the chart, not over a window or menu.
    pub over_chart: bool,
    /// The host's clock, in seconds.
    pub now: f64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum FavoritesPopup {
    #[default]
    Closed,
    /// Ctrl went down alone at `since`; opens once held [`POPUP_HOLD_S`].
    Waiting {
        since: f64,
    },
    Open,
    /// Ctrl joined a chord, or a pick or outside press closed the popup:
    /// nothing opens again until Ctrl is released.
    Spent,
}

impl FavoritesPopup {
    /// The next state for one frame's input. `can_open` is false on a
    /// hidden rail (an armed tool would have no indication) and with no
    /// favorites (an empty popup offers nothing).
    #[must_use]
    pub fn step(self, input: PopupInput, can_open: bool) -> Self {
        if !input.ctrl_alone {
            return Self::Closed;
        }
        let interrupted = input.chord || input.pressed_outside;
        match self {
            Self::Closed if interrupted => Self::Spent,
            Self::Closed => Self::Waiting { since: input.now },
            Self::Waiting { .. } | Self::Open if interrupted => Self::Spent,
            Self::Waiting { since }
                if can_open && input.over_chart && input.now - since >= POPUP_HOLD_S =>
            {
                Self::Open
            }
            Self::Open if !can_open => Self::Spent,
            state => state,
        }
    }

    /// Seconds until a waiting popup is due to open, so the host repaints
    /// then; `None` when nothing is pending.
    #[must_use]
    pub fn wakeup(self, now: f64) -> Option<f64> {
        match self {
            Self::Waiting { since } => Some((since + POPUP_HOLD_S - now).max(0.0)),
            Self::Closed | Self::Open | Self::Spent => None,
        }
    }
}

#[cfg(test)]
#[path = "favorites_popup_tests.rs"]
mod tests;
