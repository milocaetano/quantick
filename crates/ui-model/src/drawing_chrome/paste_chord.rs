//! When a paste shortcut pastes the copied drawing: once per gesture, on the
//! first signal the platform delivers.
//!
//! `egui-winit` turns Ctrl+V (and Shift+Insert) into `Event::Paste` on the
//! press only while the OS clipboard holds text, and swallows the pressed key
//! either way. The key's release always arrives, carrying whatever modifiers
//! are still held — none when the trader lets go of Ctrl first. A release
//! whose press was never seen is therefore the swallowed chord, while one
//! after a plain keystroke is not a paste.

/// One frame's paste signals, as the host reads them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PasteSignals {
    /// The platform's paste event arrived.
    pub event: bool,
    /// The chord's modifier is held: Ctrl/Cmd for V, Shift for Insert.
    pub chord: bool,
    /// The paste key was seen going down.
    pub pressed: bool,
    /// The paste key came up.
    pub released: bool,
}

/// The paste gesture in progress, across the frames it spans.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PasteChord {
    /// This gesture already pasted; its release and key repeats do not.
    fired: bool,
    /// The key went down as a plain keystroke, not as the chord.
    plain_press: bool,
}

impl PasteChord {
    /// Whether this frame pastes.
    pub fn observe(&mut self, signals: PasteSignals) -> bool {
        let mut paste = false;
        if signals.chord && (signals.event || signals.pressed) {
            paste = !self.fired;
            self.fired = true;
        } else if signals.event {
            // A platform paste with no chord held belongs to no key gesture.
            paste = true;
        } else if signals.pressed {
            self.plain_press = true;
        }
        if signals.released {
            paste |= !self.fired && (signals.chord || !self.plain_press);
            *self = Self::default();
        }
        paste
    }
}

#[cfg(test)]
#[path = "paste_chord_tests.rs"]
mod tests;
