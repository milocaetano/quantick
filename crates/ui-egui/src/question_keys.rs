//! The keyboard while the app asks a question ([`crate::widgets::ask`]): no
//! window hears a key, and the question alone gets them back.
//! Contract: every window's pass calls [`hold`] before it paints anything that
//! reads a key, or [`follow`] where a chart has a window of its own. Once the
//! question is gone, what was held through it acts only when pressed again: the
//! modifiers stay off until they change, and `quantick_ui_model::key_presses`
//! sees to the keys.

use eframe::egui::{Context, Event, Id, Key, Modifiers};
use quantick_session::prompt::{Prompt, PromptKey};

use crate::widgets::{HeldKeys, hold_keys, release_keys};

fn asking_id() -> Id {
    Id::unique("question_up")
}

fn held_id(ctx: &Context) -> Id {
    Id::unique(("question_keys", ctx.viewport_id()))
}

fn mark_id(ctx: &Context, prompt: &Prompt) -> Id {
    let asked = (&prompt.id, &prompt.title, &prompt.body, &prompt.buttons);
    Id::unique(("question_mark", ctx.viewport_id(), asked))
}

/// egui reads Tab before the question takes it, and moves the focus to a control
/// behind: the pass after it gives the focus back.
fn keep_focus(ctx: &Context, asking: bool) {
    let id = Id::unique(("question_focus", ctx.viewport_id()));
    let before = ctx.data_mut(|data| data.remove_temp::<Option<Id>>(id));
    let focus = ctx.memory_mut(|memory| {
        let now = memory.focused();
        match before {
            Some(Some(back)) if now != Some(back) => memory.request_focus(back),
            Some(None) => now.into_iter().for_each(|now| memory.surrender_focus(now)),
            _ => {}
        }
        memory.focused()
    });
    if asking && ctx.input(|input| input.key_pressed(Key::Tab)) {
        ctx.data_mut(|data| data.insert_temp(id, focus));
        ctx.request_repaint();
    }
}

/// Note whether the app is `asking`, and if so take this window's keys. The
/// modifiers go too, off the pointer's presses as well: with one held, a click
/// on a chart would rest an order.
pub(crate) fn hold(ctx: &Context, asking: bool) {
    ctx.data_mut(|data| data.insert_temp(asking_id(), asking));
    keep_focus(ctx, asking);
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

fn prompt_key(event: &Event) -> Option<PromptKey> {
    let Event::Key {
        key,
        pressed: true,
        modifiers,
        ..
    } = event
    else {
        return None;
    };
    match key {
        Key::Enter if modifiers.matches_logically(Modifiers::NONE) => Some(PromptKey::Enter),
        Key::Tab if modifiers.matches_exact(Modifiers::NONE) => Some(PromptKey::Next),
        Key::Tab if modifiers.matches_exact(Modifiers::SHIFT) => Some(PromptKey::Previous),
        _ => None,
    }
}

/// [`Prompt::keyed`] over this pass's keys. A mark lasts while its question is
/// painted pass after pass, until [`unmark`].
pub(crate) fn read(ctx: &Context, prompt: &Prompt) -> (Option<usize>, Option<usize>) {
    let id = mark_id(ctx, prompt);
    let pass = ctx.cumulative_pass_nr();
    let keys: Vec<_> = ctx.input(|input| input.events.iter().filter_map(prompt_key).collect());
    ctx.data_mut(|data| {
        let last = data.get_temp::<(u64, Option<usize>)>(id);
        let last = last.filter(|(at, _)| at + 1 >= pass);
        let (marked, pressed) = prompt.keyed(last.and_then(|(_, marked)| marked), keys);
        data.insert_temp(id, (pass, marked));
        (marked, pressed)
    })
}

/// `prompt` was answered: asked again, it starts at its own answer.
pub(crate) fn unmark(ctx: &Context, prompt: &Prompt) {
    let id = mark_id(ctx, prompt);
    ctx.data_mut(|data| data.remove_temp::<(u64, Option<usize>)>(id));
}
