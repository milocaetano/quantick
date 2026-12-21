//! Getting the trader's attention: a popup, a toast, a sound.
//!
//! These are the only capabilities in the tier that cannot be undone. A
//! drawing can be removed and the chart is as it was; a sound has already been
//! heard, and a popup has already taken the eye of someone reading a tape.
//! That is why they carry their own effect policy (`notify`) with the
//! `user_interrupt` risk flag the contract then *requires* of every capability
//! under it, why sound is off by default and needs its own scope, and why they
//! have a rate and burst limit of their own, stricter than an ordinary call's.
//!
//! The budget itself is the access's ([`JournalAccess::allow_notification`]): it is per
//! connection, and its clock is the window's. What is decided here is the
//! order — budget first, then the surface, then the journal — and the words.
//!
//! Rate class: a human or an agent asking for attention. Never per trade,
//! never per frame.

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::{Family, Lend};
use quantick_control_host::authority::ANNOTATE_PERMISSION_ID;

use quantick_control::{
    error::{ControlError, codes},
    limits::{CONTROL_NOTIFICATION_BURST, CONTROL_NOTIFICATION_RATE_PER_MINUTE},
    registry::RegistryError,
};
use quantick_control_host::{
    admission::known_error,
    authority::{NOTIFY_PERMISSION_ID, NOTIFY_SOUND_PERMISSION_ID},
    journal::NewEvent,
    wire::actor_kind_name,
};
use quantick_control_wire::notify::{
    AUDIBLE, AgentPopup, NOTIFICATION_EVENT_KIND, NOTIFY, NotifyChannel, NotifyInput, NotifyResult,
    POPUP_CAPABILITY_ID, SOUND_CAPABILITY_ID, TOAST_CAPABILITY_ID, notification,
};
use serde_json::{Value, json};

use quantick_control_host::actions::ActionRegistry;

/// The three lanes the assistant answers on: its popup, the window's
/// acknowledgement toast, and the attention sound.
pub trait Attention {
    /// Open the assistant's popup; a second replaces the first.
    fn show_popup(&mut self, popup: AgentPopup);
    /// Post one line to the window's acknowledgement lane.
    fn show_toast(&mut self, message: String);
    /// Ask for the platform's attention sound; the reason it could not be
    /// made, if it could not.
    fn sound_alert(&mut self) -> Option<String>;
}

/// The notify family: every call borrows the window's [`Attention`] lanes.
pub struct Notify;

impl Family for Notify {
    type Lent<'a> = Box<dyn Attention + 'a>;
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: Attention + 'a> From<T> for Box<dyn Attention + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
}

/// Post one line to the window's acknowledgement lane, as the trader's own
/// hand does.
pub fn toast<H: Lend<Notify> + ?Sized>(host: &mut H, message: String) {
    Lend::<Notify>::lend(host).show_toast(message);
}

/// What a notification needs of the control access it runs in.
pub trait NotifyAccess {
    /// Journal one event, stamped by the access's own clock.
    fn record_event(&mut self, event: NewEvent);
}

/// Dock the three notification capabilities.
///
/// # Errors
/// A capability is already docked.
pub fn register<H: Lend<Notify> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<Popup, H, A>(registry)?;
    dock_call::<Toast, H, A>(registry)?;
    dock_call::<Sound, H, A>(registry)
}

/// `notify.popup`: the assistant's popup over the chart.
pub struct Popup;
impl<H: Lend<Notify> + ?Sized> Call<H> for Popup {
    type Input = NotifyInput;
    type Answer = NotifyResult;
    const SPEC: CallSpec = CallSpec::journaled(
        notification(
            POPUP_CAPABILITY_ID,
            "Raise a popup",
            "Opens a small window over the chart carrying one message, attributed to whoever asked for it, dismissed by the trader.",
            &[ANNOTATE_PERMISSION_ID, NOTIFY_PERMISSION_ID],
            NOTIFY,
        ),
        NOTIFICATION_EVENT_KIND,
    );
    fn run<A: JournalAccess>(
        input: NotifyInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<NotifyResult, ControlError> {
        raise(host, cx, input, NotifyChannel::Popup)
    }
    fn entry(asked: Value, answer: &Value) -> Value {
        delivered(&asked, answer)
    }
}

/// `notify.toast`: one line on the window's acknowledgement lane.
pub struct Toast;
impl<H: Lend<Notify> + ?Sized> Call<H> for Toast {
    type Input = NotifyInput;
    type Answer = NotifyResult;
    const SPEC: CallSpec = CallSpec::journaled(
        notification(
            TOAST_CAPABILITY_ID,
            "Raise a toast",
            "Posts one line to the window's acknowledgement lane, attributed to whoever asked for it.",
            &[ANNOTATE_PERMISSION_ID, NOTIFY_PERMISSION_ID],
            NOTIFY,
        ),
        NOTIFICATION_EVENT_KIND,
    );
    fn run<A: JournalAccess>(
        input: NotifyInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<NotifyResult, ControlError> {
        raise(host, cx, input, NotifyChannel::Toast)
    }
    fn entry(asked: Value, answer: &Value) -> Value {
        delivered(&asked, answer)
    }
}

/// `notify.sound`: the platform's attention sound.
pub struct Sound;
impl<H: Lend<Notify> + ?Sized> Call<H> for Sound {
    type Input = NotifyInput;
    type Answer = NotifyResult;
    const SPEC: CallSpec = CallSpec::journaled(
        notification(
            SOUND_CAPABILITY_ID,
            "Sound an alert",
            "Asks the platform to make an audible alert. Needs its own scope, which is off by default, and reports honestly when this build has no audio backend.",
            &[ANNOTATE_PERMISSION_ID, NOTIFY_SOUND_PERMISSION_ID],
            AUDIBLE,
        ),
        NOTIFICATION_EVENT_KIND,
    );
    fn run<A: JournalAccess>(
        input: NotifyInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<NotifyResult, ControlError> {
        raise(host, cx, input, NotifyChannel::Sound)
    }
    fn entry(asked: Value, answer: &Value) -> Value {
        delivered(&asked, answer)
    }
}

/// The journal row of one notification: the channel, the message and whether
/// it was delivered.
fn delivered(asked: &Value, answer: &Value) -> Value {
    json!({
        "channel": answer["channel"],
        "message": asked["message"],
        "delivered": answer["raised"],
    })
}

/// One notification path: budget first, then the surface; the journal row
/// follows from the call.
fn raise<H: Lend<Notify> + ?Sized, A: JournalAccess>(
    host: &mut H,
    cx: &mut CallCx<'_, A>,
    input: NotifyInput,
    channel: NotifyChannel,
) -> Result<NotifyResult, ControlError> {
    let actor = cx.actor;
    // The budget is per actor, checked before anything is shown: a client
    // that floods is refused at the door rather than after the tenth popup.
    if let Err(retry_after) = cx.access.allow_notification(actor) {
        let mut error = known_error(
            codes::BACKPRESSURE,
            "this client's notification budget is spent",
            true,
        );
        error.context.next_steps = vec![format!(
            "Notifications are limited to {CONTROL_NOTIFICATION_RATE_PER_MINUTE} per minute with a burst of {CONTROL_NOTIFICATION_BURST}; retry in about {} second(s).",
            retry_after.as_secs().max(1)
        )];
        return Err(error);
    }
    // Attribution is the interface's, never the caller's: the trader always
    // reads who asked, in the same words on every channel.
    let author = format!(
        "{} ({})",
        actor.client_name,
        actor_kind_name(actor.actor_kind)
    );
    let displayed_text = format!("{} — {author}", input.message);
    let mut lanes = Lend::<Notify>::lend(host);
    let unavailable_reason = match channel {
        NotifyChannel::Popup => {
            lanes.show_popup(AgentPopup {
                title: input
                    .title
                    .unwrap_or_else(|| "Message from an assistant".to_owned()),
                message: input.message,
                author,
            });
            None
        }
        NotifyChannel::Toast => {
            lanes.show_toast(displayed_text.clone());
            None
        }
        NotifyChannel::Sound => lanes.sound_alert(),
    };
    Ok(NotifyResult {
        channel: channel.id().to_owned(),
        raised: unavailable_reason.is_none(),
        displayed_text,
        unavailable_reason,
    })
}

#[cfg(test)]
#[path = "notify_tests.rs"]
mod notify_tests;
