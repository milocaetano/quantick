//! When a paste shortcut pastes the copied drawing: once per gesture, on the
//! first signal the platform delivers.
//!
//! `egui-winit` turns Ctrl+V (and Shift+Insert) into `Event::Paste` on the
//! press only while the OS clipboard holds text, and swallows the pressed key
//! either way. The key's release always arrives, carrying whatever modifiers
//! are still held — none when the trader lets go of Ctrl first. A release is
//! therefore the swallowed chord when the chord's modifier was seen since the
//! window last changed focus and no plain press of the key was; the host
//! observes every frame, so a plain press is never missed.

/// One frame's raw paste facts, as the host reads them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PasteKeys {
    /// The platform's paste event arrived.
    pub event: bool,
    /// Ctrl (Cmd on macOS) is held: V's chord modifier.
    pub command: bool,
    /// Shift is held: Insert's chord modifier.
    pub shift: bool,
    pub v_pressed: bool,
    pub v_released: bool,
    pub insert_pressed: bool,
    pub insert_released: bool,
    /// The window gained or lost focus: a gesture begun or ended in another
    /// window is no paste here.
    pub focus_changed: bool,
}

/// The paste gesture in progress, across the frames it spans.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PasteChord {
    /// This gesture already pasted; its release and key repeats do not.
    fired: bool,
    /// The chord's modifier was held on some frame of this gesture.
    chord_seen: bool,
    /// The key went down as a plain keystroke, not as the chord.
    plain_press: bool,
}

impl PasteChord {
    /// Whether this frame pastes.
    pub fn observe(&mut self, keys: PasteKeys) -> bool {
        if keys.focus_changed {
            *self = Self::default();
        }
        let chord = if keys.v_pressed || keys.v_released {
            keys.command
        } else if keys.insert_pressed || keys.insert_released {
            keys.shift
        } else {
            keys.command || keys.shift
        };
        self.chord_seen |= chord;
        let mut paste = false;
        if chord && (keys.event || keys.v_pressed || keys.insert_pressed) {
            paste = !self.fired;
            self.fired = true;
        } else if keys.event {
            // A platform paste with no chord held belongs to no key gesture.
            paste = true;
        } else if keys.v_pressed || keys.insert_pressed {
            self.plain_press = true;
        }
        if keys.v_released || keys.insert_released {
            paste |= !self.fired && self.chord_seen && !self.plain_press;
            *self = Self::default();
        }
        paste
    }
}

#[cfg(test)]
#[path = "paste_chord_tests.rs"]
mod tests;
