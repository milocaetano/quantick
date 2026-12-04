//! Drawing keyboard commands: which chord means which edit, and the Escape
//! cancellation order. The caller reads the keys and performs each act; the
//! caller reports whether a layer consumed Escape; no guessed paper facts.
use smallvec::SmallVec;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscapeLayer {
    Rail,
    Paper,
    Confirmation,
    QuickRange,
    InlineText,
    Draft,
    Selection,
    /// An armed tool other than the pointer: Esc puts it down.
    Pointer,
    /// A history run loading on the active tab: Esc cancels it and keeps
    /// what arrived, only when no drawing or pointer layer wanted the key.
    HistoryRun,
}

pub fn consume_escape(mut attempt: impl FnMut(EscapeLayer) -> bool) {
    use EscapeLayer::*;
    for layer in [
        Rail,
        Paper,
        Confirmation,
        QuickRange,
        InlineText,
        Draft,
        Selection,
        Pointer,
        HistoryRun,
    ] {
        if attempt(layer) {
            return;
        }
    }
}

/// One frame's raw drawing keys: presses, held modifiers and whether the
/// platform's own copy event or the paste gesture (`PasteChord`) fired.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DrawingKeyPress {
    pub command: bool,
    pub shift: bool,
    pub alt: bool,
    pub escape: bool,
    pub delete: bool,
    pub backspace: bool,
    pub z: bool,
    pub y: bool,
    pub l: bool,
    pub h: bool,
    pub d: bool,
    pub c: bool,
    pub copy_event: bool,
    pub paste: bool,
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
}

/// One drawing edit a frame's keys ask for, in the order the caller runs it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KeyAct {
    /// Escape: cancel one layer through [`consume_escape`].
    CancelLayer,
    /// Backspace during placement: drop the draft's last anchor.
    StepBackDraft,
    DeleteSelected,
    Undo,
    Redo,
    ToggleLock,
    ToggleHide,
    Duplicate,
    Copy,
    Paste,
    /// Move the selection by whole bars and by pixels of its own axis.
    Nudge {
        bars: f32,
        px: f32,
    },
}

/// Shift turns an arrow nudge into ten steps (UX spec).
pub const SHIFT_NUDGE_STEPS: f32 = 10.0;

/// The acts `keys` ask for. `drafting` hands Del to nobody and Backspace to
/// the draft; with `pointer_on_dock` Del and Backspace are the dock's (the
/// Trades ledger deletes a session there), never the selected drawing's.
pub fn plan(
    keys: &DrawingKeyPress,
    drafting: bool,
    pointer_on_dock: bool,
) -> SmallVec<[KeyAct; 8]> {
    let mut acts = SmallVec::new();
    let delete = !pointer_on_dock && keys.delete;
    let backspace = !pointer_on_dock && keys.backspace;
    let step = if keys.shift { SHIFT_NUDGE_STEPS } else { 1.0 };
    let bars = (f32::from(keys.right) - f32::from(keys.left)) * step;
    let px = (f32::from(keys.up) - f32::from(keys.down)) * step;
    for (wanted, act) in [
        (keys.escape, KeyAct::CancelLayer),
        (drafting && backspace, KeyAct::StepBackDraft),
        (!drafting && (delete || backspace), KeyAct::DeleteSelected),
        (keys.command && !keys.shift && keys.z, KeyAct::Undo),
        (
            keys.command && (keys.y || (keys.shift && keys.z)),
            KeyAct::Redo,
        ),
        (keys.alt && keys.l, KeyAct::ToggleLock),
        (keys.alt && keys.h, KeyAct::ToggleHide),
        (keys.command && keys.d, KeyAct::Duplicate),
        (keys.copy_event || (keys.command && keys.c), KeyAct::Copy),
        (keys.paste, KeyAct::Paste),
        (bars != 0.0 || px != 0.0, KeyAct::Nudge { bars, px }),
    ] {
        if wanted {
            acts.push(act);
        }
    }
    acts
}

#[cfg(test)]
#[path = "drawing_commands_tests.rs"]
mod key_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paper_consumption_prevents_every_drawing_cancellation() {
        let mut visited = Vec::new();
        consume_escape(|layer| {
            visited.push(layer);
            layer == EscapeLayer::Paper
        });
        assert_eq!(visited, [EscapeLayer::Rail, EscapeLayer::Paper]);
    }
    #[test]
    fn absent_gestures_reach_pointer_after_the_inline_editor() {
        let mut visited = Vec::new();
        consume_escape(|layer| {
            visited.push(layer);
            false
        });
        assert_eq!(
            visited,
            [
                EscapeLayer::Rail,
                EscapeLayer::Paper,
                EscapeLayer::Confirmation,
                EscapeLayer::QuickRange,
                EscapeLayer::InlineText,
                EscapeLayer::Draft,
                EscapeLayer::Selection,
                EscapeLayer::Pointer,
                EscapeLayer::HistoryRun
            ]
        );
    }
    #[test]
    fn an_armed_tool_takes_escape_before_a_history_run() {
        let mut visited = Vec::new();
        consume_escape(|layer| {
            visited.push(layer);
            layer == EscapeLayer::Pointer
        });
        assert!(!visited.contains(&EscapeLayer::HistoryRun));
    }
}
