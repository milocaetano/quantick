//! Deterministic acknowledgement arbitration; time is supplied in nanoseconds.
use quantick_paper::account::{AccountNotice, ToastKind};
use std::borrow::Cow;
/// The panes an Undo restores, each as (stable tab id, side).
pub type Panes = Vec<(u64, quantick_chart_interaction::pane::PaneSide)>;
const WINDOW: i128 = 8_000_000_000;
#[derive(Debug, PartialEq)]
struct Pending {
    kind: ToastKind,
    message: Cow<'static, str>,
    shown_at: i128,
    /// The panes (tab id, side) the Undo this note offers restores; empty when it offers none.
    undo: Panes,
}
#[derive(Default, Debug, PartialEq)]
pub struct State {
    pending: Option<Pending>,
    deferred: Option<Cow<'static, str>>,
}
impl State {
    pub fn message(&self) -> Option<&str> {
        self.pending.as_ref().map(|p| p.message.as_ref())
    }
    /// What is on screen, for the account whose warning it may be.
    pub fn shown(&self) -> Option<(ToastKind, &str)> {
        self.pending.as_ref().map(|p| (p.kind, p.message.as_ref()))
    }
    pub fn offers_undo(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| !p.undo.is_empty())
    }
    /// Whether the toast may take the pointer: only one with something to
    /// press. A plain notice leaves the chart under it usable.
    pub fn takes_pointer(&self) -> bool {
        self.offers_undo()
    }
}
#[derive(Debug, PartialEq)]
pub enum Intent {
    Note {
        message: Cow<'static, str>,
        now: i128,
    },
    /// Shown at once, over an Undo too: the next press depends on it.
    Warn {
        message: Cow<'static, str>,
        now: i128,
    },
    NoteWithUndo {
        message: Cow<'static, str>,
        now: i128,
        panes: Panes,
    },
    /// A further sentence on the toast that offers Undo, which stays on
    /// offer; a plain note when none does.
    Append {
        message: String,
        now: i128,
    },
    Tick(i128),
    Undo,
}
#[derive(Default, Debug, PartialEq)]
pub struct Effects {
    /// The panes to undo on; empty when nothing was asked.
    pub undo_drawing: Panes,
}
pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;
    fn update(state: &mut State, intent: Intent) -> Effects {
        match intent {
            Intent::Note { message, now } => {
                if state.pending.as_ref().is_some_and(|p| {
                    !p.undo.is_empty() && now.saturating_sub(p.shown_at).max(0) < WINDOW
                }) {
                    state.deferred = Some(message);
                } else {
                    state.pending = Some(Pending {
                        kind: ToastKind::Note,
                        message,
                        shown_at: now,
                        undo: Vec::new(),
                    });
                }
            }
            Intent::Warn { message, now } => {
                state.deferred = None;
                state.pending = Some(Pending {
                    kind: ToastKind::PressAgain,
                    message,
                    shown_at: now,
                    undo: Vec::new(),
                });
            }
            Intent::NoteWithUndo { message, now, panes } => {
                state.deferred = None;
                state.pending = Some(Pending {
                    kind: ToastKind::Note,
                    message,
                    shown_at: now,
                    undo: panes,
                });
            }
            Intent::Append { message, now } => match state.pending.as_mut() {
                Some(pending) if !pending.undo.is_empty() => {
                    pending.message = format!("{} {message}", pending.message).into();
                }
                _ => {
                    let message = message.into();
                    return Self::update(state, Intent::Note { message, now });
                }
            },
            Intent::Tick(now) => {
                if state
                    .pending
                    .as_ref()
                    .is_some_and(|p| now.saturating_sub(p.shown_at).max(0) >= WINDOW)
                {
                    state.pending = None;
                }
                if state.pending.is_none()
                    && let Some(message) = state.deferred.take()
                {
                    state.pending = Some(Pending {
                        kind: ToastKind::Note,
                        message,
                        shown_at: now,
                        undo: Vec::new(),
                    });
                }
            }
            Intent::Undo => {
                let undo_drawing = state.pending.take().map(|p| p.undo).unwrap_or_default();
                return Effects { undo_drawing };
            }
        }
        Effects::default()
    }
}
/// Choose which settled paper acknowledgements reach the one toast slot.
///
/// `settled` yields `(tab index, symbol, notice)` and is drained in full,
/// so a caller may settle each tab lazily inside it. Returns
/// `(watched, background)`: the `active` tab's message as raised, and the
/// first other tab's prefixed by its market. The interpunct is the window's
/// own separator; the messages already carry a colon (`SIM: …`), so a
/// second one would read as two labels.
pub fn pick_settlement<'a>(
    active: usize,
    settled: impl IntoIterator<Item = (usize, &'a str, AccountNotice)>,
) -> (Option<AccountNotice>, Option<AccountNotice>) {
    let mut watched = None;
    let mut background = None;
    for (index, symbol, mut notice) in settled {
        if index == active {
            watched = Some(notice);
        } else if background.is_none() {
            notice.words = format!("{symbol} · {}", notice.words);
            background = Some(notice);
        }
    }
    (watched, background)
}
#[cfg(test)]
#[path = "toast/tests.rs"]
mod tests;
