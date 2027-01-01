//! Assistant notification presentation state; notification policy stays in control-handlers' wire module.
use std::collections::BTreeSet;

use quantick_control_wire::notify::AgentPopup;
use quantick_paper::account::{EXIT_NOT_SENT, POSITION_TURNED};
use quantick_stores::alerts::{HeldKind, HeldNotice};

#[derive(Default, Debug, PartialEq, Eq)]
pub struct State {
    /// Shown first, and only a newer one replaces it.
    held: Option<AgentPopup>,
    /// The positions the lock no longer watches; shown next.
    unwatched: Option<(AgentPopup, Vec<String>)>,
    /// The positions the trader dismissed there: not raised again.
    dismissed: BTreeSet<String>,
    pending: Option<AgentPopup>,
}
impl State {
    pub fn pending(&self) -> Option<&AgentPopup> {
        let unwatched = self.unwatched.as_ref().map(|(popup, _)| popup);
        (self.held.as_ref()).or(unwatched).or(self.pending.as_ref())
    }
}

#[derive(Debug)]
pub enum Intent {
    Show(AgentPopup),
    /// Show over any other popup until the trader dismisses it.
    Hold(AgentPopup),
    /// Change the held popup; nothing once the trader dismissed it.
    UpdateHeld(AgentPopup),
    /// The positions the lock no longer watches, by key; none takes it away.
    Unwatched(AgentPopup, Vec<String>),
    Dismiss,
    WindowClosed,
}

impl Intent {
    /// A local alert's popup.
    #[must_use]
    pub fn alert(title: String, message: String) -> Self {
        let author = "Local alert".to_owned();
        Self::Show(AgentPopup {
            title,
            message,
            author,
        })
    }

    /// The popup a held notice asks for.
    #[must_use]
    pub fn held(notice: HeldNotice) -> Self {
        let HeldNotice {
            title,
            message,
            kind,
        } = notice;
        match kind {
            HeldKind::LockClose { update } => Self::lock(title, message, update),
            HeldKind::Unwatched { positions } => {
                let author = "Trading lock".to_owned();
                let popup = AgentPopup {
                    title,
                    message,
                    author,
                };
                Self::Unwatched(popup, positions)
            }
        }
    }

    /// The popup of a close or a stop the broker did not get, the trading
    /// lock's or the trader's, held until it is dismissed; an `update` only
    /// changes the one shown.
    #[must_use]
    pub fn lock(title: String, message: String, update: bool) -> Self {
        let author = "Broker orders".to_owned();
        let popup = AgentPopup {
            title,
            message,
            author,
        };
        if update {
            Self::UpdateHeld(popup)
        } else {
            Self::Hold(popup)
        }
    }
}

/// Show `newer` in place of `held`; beside a position turned or an exit that
/// was not sent, both stay said until dismissed, and the same said anew is
/// counted.
fn replace(held: &mut AgentPopup, newer: AgentPopup, update: bool) {
    let either = |title: &str| held.title == title || newer.title == title;
    let kept = [POSITION_TURNED, EXIT_NOT_SENT]
        .into_iter()
        .find(|title| either(title));
    let Some(title) = kept else {
        *held = newer;
        return;
    };
    if !held.message.contains(&newer.message) {
        held.message = format!("{}\n{}", held.message, newer.message);
        title.clone_into(&mut held.title);
    } else if !update {
        held.message.push_str("\nAgain.");
    }
}

pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = ();
    fn update(state: &mut State, intent: Intent) {
        match intent {
            Intent::Show(popup) => state.pending = Some(popup),
            Intent::Hold(popup) => match &mut state.held {
                Some(held) => replace(held, popup, false),
                None => state.held = Some(popup),
            },
            Intent::UpdateHeld(popup) => {
                if let Some(held) = &mut state.held {
                    replace(held, popup, true);
                }
            }
            Intent::Unwatched(popup, positions) => {
                let new = positions.iter().any(|key| !state.dismissed.contains(key));
                state.unwatched = new.then_some((popup, positions));
            }
            Intent::Dismiss | Intent::WindowClosed => {
                if state.held.take().is_some() {
                    return;
                }
                match state.unwatched.take() {
                    Some((_, positions)) => state.dismissed.extend(positions),
                    None => state.pending = None,
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "agent_popup_tests.rs"]
mod agent_popup_tests;
