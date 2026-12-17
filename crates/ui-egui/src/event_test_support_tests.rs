//! The egui input events tests inject, built once: a primary-button press or
//! release, a move to a point and a press there, and a key press. A test that
//! needs a different button or a repeat builds that event itself.

use eframe::egui;

/// The primary button pressed or released at `pos`, with no modifier held.
pub(crate) fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// The pointer moves to `pos`, then the primary button is pressed or released
/// there: the pair a real hand sends.
pub(crate) fn press_at(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![egui::Event::PointerMoved(pos), pointer_button(pos, pressed)]
}

/// `key` pressed with `modifiers` held.
pub(crate) fn key_press_with(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// `key` pressed with no modifier held.
pub(crate) fn key_press(key: egui::Key) -> egui::Event {
    key_press_with(key, egui::Modifiers::NONE)
}
