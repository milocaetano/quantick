//! The order keys that send once a press, however long they are held.
//!
//! egui's own repeat mark is not enough: `quantick_ui_model::key_presses` says why
//! and decides which press is new; this file hands it the window's events.

use std::collections::HashMap;

use eframe::egui;
use quantick_ui_model::key_presses::{KeyHeard, KeyPresses};

use super::{
    PAPER_BUY_SHORTCUT, PAPER_FLATTEN_SHORTCUT, PAPER_REVERSE_SHORTCUT, PAPER_SELL_SHORTCUT,
};

/// The keys that trade once a press: buy, sell, reverse and flatten.
fn once_a_press() -> [egui::Key; 4] {
    [
        PAPER_BUY_SHORTCUT,
        PAPER_SELL_SHORTCUT,
        PAPER_REVERSE_SHORTCUT,
        PAPER_FLATTEN_SHORTCUT,
    ]
    .map(|shortcut| shortcut.logical_key)
}

/// Hears the order keys of each window before egui or a surface does, so a
/// held key stays held through a prompt or a focus change.
pub(in crate::app) struct OrderKeys {
    windows: HashMap<egui::ViewportId, KeyPresses<egui::Key, egui::Modifiers>>,
    /// Whether a key is physically down now.
    held: fn(egui::Key) -> bool,
}

impl Default for OrderKeys {
    fn default() -> Self {
        Self::new(|key| {
            // A test never reads the keyboard of the machine it runs on.
            !cfg!(test) && key.name().chars().all(quantick_platform::letter_held)
        })
    }
}

impl OrderKeys {
    pub(in crate::app) fn new(held: fn(egui::Key) -> bool) -> Self {
        let windows = HashMap::new();
        Self { windows, held }
    }
}

impl egui::Plugin for OrderKeys {
    fn debug_name(&self) -> &'static str {
        "order keys"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        let Some(presses) = self.windows.get_mut(&input.viewport_id) else {
            return;
        };
        let watched = once_a_press();
        let heard = input.events.iter().filter_map(|event| match event {
            egui::Event::Key { key, .. } if !watched.contains(key) => None,
            egui::Event::Key {
                key,
                pressed,
                modifiers,
                ..
            } => Some(if *pressed {
                KeyHeard::Down(*key, *modifiers)
            } else {
                KeyHeard::Up(*key)
            }),
            egui::Event::WindowFocused(true) => Some(KeyHeard::FocusGained),
            egui::Event::WindowFocused(false) => Some(KeyHeard::FocusLost),
            _ => None,
        });
        presses.hear(heard, &watched, self.held);
    }
}

/// Listen for the order keys of this window from now on.
pub(in crate::app) fn hear_order_keys(ctx: &egui::Context) {
    let keys = ctx.plugin_or_default::<OrderKeys>();
    let (keys, window) = (&mut *keys.lock(), ctx.viewport_id());
    let first = || KeyPresses::new(&once_a_press(), keys.held);
    keys.windows.entry(window).or_insert_with(first);
}

/// Consumes an order key however it is held; answers whether this pass has a
/// new press of it. Two new presses in one pass are one answer.
pub(in crate::app) fn take_order_press(
    ctx: &egui::Context,
    shortcut: &egui::KeyboardShortcut,
) -> bool {
    let window = ctx.viewport_id();
    let asked = |(key, modifiers): (egui::Key, egui::Modifiers)| {
        key == shortcut.logical_key && modifiers.matches_logically(shortcut.modifiers)
    };
    let fresh = ctx
        .with_plugin(|keys: &mut OrderKeys| {
            let presses = keys.windows.get(&window);
            presses.is_some_and(|presses| presses.fresh().any(asked))
        })
        .unwrap_or_default();
    ctx.input_mut(|input| input.consume_shortcut(shortcut)) && fresh
}
