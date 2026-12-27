//! The keyboard while the app asks a question ([`crate::widgets::ask`]): no
//! window hears a key, and the question alone gets them back.
//! Contract: every window's pass calls [`hold`] before it paints anything that
//! reads a key, or [`follow`] where a chart has a window of its own. Once the
//! question is gone, what was held through it acts only when pressed again: the
//! modifiers stay off until they change, and `quantick_ui_model::key_presses`
//! sees to the keys.

use eframe::egui::{Context, Event, Id, Modifiers};

use crate::widgets::{HeldKeys, hold_keys, release_keys};

fn asking_id() -> Id {
    Id::unique("question_up")
}

fn held_id(ctx: &Context) -> Id {
    Id::unique(("question_keys", ctx.viewport_id()))
}

/// Note whether the app is `asking`, and if so take this window's keys. The
/// modifiers go too, off the pointer's presses as well: with one held, a click
/// on a chart would rest an order.
pub(crate) fn hold(ctx: &Context, asking: bool) {
    ctx.data_mut(|data| data.insert_temp(asking_id(), asking));
    if !asking {
        return;
    }
    let held: (u64, HeldKeys) = (ctx.cumulative_pass_nr(), hold_keys(ctx));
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

/// Give the question the keys this pass held in its window, and none on the
/// pass that raised it: they were typed before it showed.
pub(crate) fn give_back(ctx: &Context) {
    drop(hold_keys(ctx));
    let id = held_id(ctx);
    let held = ctx.data_mut(|data| data.remove_temp::<(u64, HeldKeys)>(id));
    if let Some((_, keys)) = held.filter(|(pass, _)| *pass == ctx.cumulative_pass_nr()) {
        release_keys(ctx, keys);
    }
}
