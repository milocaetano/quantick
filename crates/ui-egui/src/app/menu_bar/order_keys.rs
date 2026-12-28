//! The order keys, and the letters that arm a tool: which presses of them act,
//! however long they are held.
//!
//! egui's own repeat mark is not enough: `quantick_ui_model::key_presses` says why
//! and decides which press is new; this file hands it the window's events.

use std::collections::HashMap;
use std::sync::LazyLock;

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

/// The keys that press the button with the focus, a Buy among them.
fn button_keys() -> [egui::Key; 2] {
    [egui::Key::Enter, egui::Key::Space]
}

/// Every key heard.
static WATCHED: LazyLock<Vec<egui::Key>> = LazyLock::new(|| {
    let tools = quantick_drawings::DRAWING_TOOLS.into_iter();
    let letters = tools.filter_map(|tool| crate::drawings::shortcut_key(tool.shortcut()?));
    let mut keys: Vec<_> = letters.chain(order_keys()).chain(button_keys()).collect();
    keys.sort_unstable();
    keys.dedup();
    keys
});

/// Whether the keyboard has `key` down now, whichever window has the focus.
fn physically_held(key: egui::Key) -> bool {
    // A test never reads the keyboard of the machine it runs on.
    !cfg!(test)
        && match key {
            egui::Key::Enter => quantick_platform::letter_held('\r'),
            egui::Key::Space => quantick_platform::letter_held(' '),
            letter => letter.name().chars().all(quantick_platform::letter_held),
        }
}

/// Hears the watched keys of each window before egui or a surface does, so a
/// held key stays held through a prompt or a focus change.
pub(in crate::app) struct OrderKeys {
    windows: HashMap<egui::ViewportId, KeyPresses<egui::Key, egui::Modifiers>>,
    /// Whether a key is physically down now.
    pub(in crate::app) held: fn(egui::Key) -> bool,
}

impl Default for OrderKeys {
    fn default() -> Self {
        Self::new(physically_held)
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
        let watched = &*WATCHED;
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
        presses.hear(heard, watched, self.held);
    }
}

/// Listen for the order keys of this window from now on.
pub(in crate::app) fn hear_order_keys(ctx: &egui::Context) {
    let keys = ctx.plugin_or_default::<OrderKeys>();
    let (keys, window) = (&mut *keys.lock(), ctx.viewport_id());
    let first = || KeyPresses::new(&WATCHED, keys.held);
    keys.windows.entry(window).or_insert_with(first);
}

/// Drop the repeats of an Enter or Space held through a question, which would
/// press the button that has the focus. Asked before anything reads a key.
pub(in crate::app) fn drop_held_buttons(ctx: &egui::Context) {
    let window = ctx.viewport_id();
    for key in button_keys() {
        let acting = ctx.with_plugin(|keys: &mut OrderKeys| {
            let presses = keys.windows.get(&window)?;
            Some(presses.acting().filter(|(of, _)| *of == key).count())
        });
        let Some(acting) = acting.flatten() else {
            continue;
        };
        ctx.input_mut(|input| {
            let pressed = |event: &egui::Event| {
                matches!(event, egui::Event::Key { key: of, pressed, .. } if *pressed && *of == key)
            };
            let heard = input.events.iter().filter(|event| pressed(event)).count();
            // The first press that acts takes the key off: all before it do not.
            let mut quiet = heard.saturating_sub(acting);
            input.events.retain(|event| {
                let drops = quiet > 0 && pressed(event);
                quiet -= usize::from(drops);
                !drops
            });
        });
    }
}

/// Drop this pass's order keys. A watched key down now, in any window, acts
/// again only once it is pressed again.
pub(in crate::app) fn set_order_keys_aside(ctx: &egui::Context) {
    ctx.with_plugin(|keys: &mut OrderKeys| {
        let windows = keys.windows.values();
        let down: Vec<_> = windows.flat_map(KeyPresses::down).copied().collect();
        for presses in keys.windows.values_mut() {
            presses.set_aside(&down);
        }
    });
}

/// Whether a press of a watched `key` this pass is new, not the repeat of one
/// held since before a question or a focus change.
pub(in crate::app) fn is_new_press(ctx: &egui::Context, key: egui::Key) -> bool {
    let window = ctx.viewport_id();
    let heard = ctx.with_plugin(|keys: &mut OrderKeys| {
        let presses = keys.windows.get(&window);
        presses.is_none_or(|presses| presses.is_new(key))
    });
    heard.unwrap_or(true)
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
