//! The egui input events tests inject, built once: a button press or release, a
//! move to a point and a primary press there, a wheel turn, and a key press or release. A test
//! that needs a held modifier on a button or a repeat builds that event itself.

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

/// The secondary button pressed or released at `pos`, with no modifier held.
pub(crate) fn secondary_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// The middle button pressed or released at `pos`, with no modifier held.
pub(crate) fn middle_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// The pointer moves to `pos`, then the wheel turns there by `dy` points.
pub(crate) fn wheel_at(pos: egui::Pos2, dy: f32) -> Vec<egui::Event> {
    let wheel = egui::Event::MouseWheel {
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, dy),
        modifiers: egui::Modifiers::NONE,
    };
    vec![egui::Event::PointerMoved(pos), wheel]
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

/// `key` released with `modifiers` held.
pub(crate) fn key_release_with(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers,
    }
}
