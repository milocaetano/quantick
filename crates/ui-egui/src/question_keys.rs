//! The keyboard while the app asks a question ([`crate::widgets::ask`]): no
//! window hears a key, and the question alone gets them back.
//! Contract: every window's pass calls [`hold`] before it paints anything that
//! reads a key, or [`follow`] where a chart has a window of its own. Once the
//! question is gone, what was held through it acts only when pressed again: the
//! modifiers stay off until they change, [`drop_held`] sees to Enter and Space,
//! and `quantick_ui_model::key_presses` to the order keys.

use eframe::egui::{Context, Event, Id, Key, Modifiers};

use crate::widgets::{HeldKeys, hold_keys, release_keys};

fn asking_id() -> Id {
    Id::unique("question_up")
}

fn held_id(ctx: &Context) -> Id {
    Id::unique(("question_keys", ctx.viewport_id()))
}

fn pressing_id() -> Id {
    Id::unique("question_pressing")
}

/// Take this pass's keys, noting which of Enter and Space are down: what
/// presses a focused button, a Buy among them.
pub(crate) fn take(ctx: &Context) -> HeldKeys {
    let held = hold_keys(ctx);
    ctx.data_mut(|data| {
        let pressing = data.get_temp_mut_or_default::<Vec<Key>>(pressing_id());
        for key in [Key::Enter, Key::Space] {
            let heard = |event: &Event| matches!(event, Event::Key { key: of, .. } if *of == key);
            let down = held.1.contains(&key);
            // A pass that hears nothing of a key held from before says nothing.
            if down || held.0.iter().any(heard) {
                pressing.retain(|other| *other != key);
                pressing.extend(down.then_some(key));
            }
        }
    });
    held
}

/// With no question up: drop the repeats of an Enter or Space held through the
/// last one, in any window, until it is released.
pub(crate) fn drop_held(ctx: &Context) {
    let held = ctx.data(|data| data.get_temp::<Vec<Key>>(pressing_id()));
    let Some(mut pressing) = held.filter(|keys| !keys.is_empty()) else {
        return;
    };
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            let Event::Key { key, pressed, .. } = event else {
                return true;
            };
            let dropped = *pressed && pressing.contains(key);
            if !pressed {
                pressing.retain(|other| other != key);
            }
            !dropped
        });
    });
    ctx.data_mut(|data| data.insert_temp(pressing_id(), pressing));
}

/// Note whether the app is `asking`, and if so take this window's keys. The
/// modifiers go too, off the pointer's presses as well: with one held, a click
/// on a chart would rest an order.
pub(crate) fn hold(ctx: &Context, asking: bool) {
    ctx.data_mut(|data| data.insert_temp(asking_id(), asking));
    if !asking {
        return;
    }
    let held: (u64, HeldKeys) = (ctx.cumulative_pass_nr(), take(ctx));
    let id = held_id(ctx);
    ctx.data_mut(|data| data.insert_temp(id, held));
    ctx.input_mut(|input| {
        input.modifiers = Modifiers::NONE;
        for event in &mut input.events {
            if let Event::ModifiersChanged(keys)
            | Event::PointerButton {
                modifiers: keys, ..
            } = event
            {
                *keys = Modifiers::NONE;
            }
        }
    });
}

/// [`hold`] in a window painted inside another's pass, by what that one noted.
pub(crate) fn follow(ctx: &Context) {
    let asking = ctx.data(|data| data.get_temp(asking_id()));
    hold(ctx, asking.unwrap_or_default());
}

/// Give the question the keys this pass held in its window.
pub(crate) fn give_back(ctx: &Context) {
    let id = held_id(ctx);
    let held = ctx.data_mut(|data| data.remove_temp::<(u64, HeldKeys)>(id));
    if let Some((_, keys)) = held.filter(|(pass, _)| *pass == ctx.cumulative_pass_nr()) {
        release_keys(ctx, keys);
    }
}
