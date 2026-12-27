//! The order keys: which presses of them act, however long they are held.
//!
//! egui's own repeat mark is not enough: `quantick_ui_model::key_presses` says why
//! and decides which press is new; this file hands it the window's events.

use std::collections::HashMap;

use eframe::egui;
use quantick_ui_model::key_presses::{KeyHeard, KeyPresses};

use super::{
    PAPER_BUY_SHORTCUT, PAPER_CANCEL_SHORTCUT, PAPER_FLATTEN_SHORTCUT, PAPER_REVERSE_SHORTCUT,
    PAPER_SELL_SHORTCUT,
};

/// The keys that trade: buy, sell, reverse, flatten and cancel.
fn order_keys() -> [egui::Key; 5] {
    [
        PAPER_BUY_SHORTCUT,
        PAPER_SELL_SHORTCUT,
        PAPER_REVERSE_SHORTCUT,
        PAPER_FLATTEN_SHORTCUT,
        PAPER_CANCEL_SHORTCUT,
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
        let watched = order_keys();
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
    let first = || KeyPresses::new(&order_keys(), keys.held);
    keys.windows.entry(window).or_insert_with(first);
}

/// Drop this pass's order keys. One down now, in any window, acts again only
/// once it is pressed again.
pub(in crate::app) fn set_order_keys_aside(ctx: &egui::Context) {
    ctx.with_plugin(|keys: &mut OrderKeys| {
        let windows = keys.windows.values();
        let down: Vec<_> = windows.flat_map(KeyPresses::down).copied().collect();
        for presses in keys.windows.values_mut() {
            presses.set_aside(&down);
        }
    });
}

/// Consumes an order key however it is held; answers whether this pass has a
/// new press of it, or a repeat where `repeats` act too. Two in one pass are
/// one answer.
pub(in crate::app) fn take_order_press(
    ctx: &egui::Context,
    shortcut: &egui::KeyboardShortcut,
    repeats: bool,
) -> bool {
    let window = ctx.viewport_id();
    let asked = |(key, modifiers): (egui::Key, egui::Modifiers)| {
        key == shortcut.logical_key && modifiers.matches_logically(shortcut.modifiers)
    };
    let acts = ctx
        .with_plugin(|keys: &mut OrderKeys| {
            let presses = keys.windows.get(&window);
            presses.is_some_and(|presses| {
                if repeats {
                    presses.acting().any(asked)
                } else {
                    presses.fresh().any(asked)
                }
            })
        })
        .unwrap_or_default();
    ctx.input_mut(|input| input.consume_shortcut(shortcut)) && acts
}
