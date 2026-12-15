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
//! Rate class: a human or an agent asking for attention. Never per trade,
//! never per frame.

use quantick_control_host::authority::{DURABLE, Posture, Spec};
use quantick_control_host::authority::{
    NOTIFY_EFFECT_ID, NOTIFY_MODULE_ID, USER_INTERRUPT_RISK_FLAG,
};

use quantick_control::registry::{EffectPersistence, IdempotencyPolicy};

use schemars::JsonSchema;

use crate::readback::{EVERY_FORBIDDEN_TEST, Expect, Readback, journal};
use quantick_control::registry::IdempotencyPolicy::Forbidden;
use serde::{Deserialize, Serialize};

// The module the notification capabilities belong to.
// Popup and toast: an interruption the trader can read and dismiss.
// Sound: off unless the trader says otherwise, because it reaches them even
// when they are not looking at the window.
// The effect every notification carries. Separate from `annotate` because
// nothing here is reversible.
// Declared by every notification: it takes attention that was somewhere else.

/// Declared by the one that also makes noise.
pub const AUDIBLE_OUTPUT_RISK_FLAG: &str = "audible_output";

pub const POPUP_CAPABILITY_ID: &str = "notify.popup";

pub const TOAST_CAPABILITY_ID: &str = "notify.toast";

pub const SOUND_CAPABILITY_ID: &str = "notify.sound";

pub const NOTIFICATION_EVENT_KIND: &str = "notify.raised";

/// The longest notification text. A popup is a sentence the trader reads
/// mid-session, not a report; the report goes in a snapshot.
pub const NOTIFICATION_TEXT_MAX_BYTES: usize = 240;

/// The longest popup title.
pub const NOTIFICATION_TITLE_MAX_BYTES: usize = 80;

/// What a notification says. The actor is not part of it: the interface
/// stamps who asked, so a client cannot sign a popup as the platform.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotifyInput {
    #[schemars(length(min = 1, max = NOTIFICATION_TEXT_MAX_BYTES))]
    pub message: String,
    /// A popup's heading. Ignored by the toast and the sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = NOTIFICATION_TITLE_MAX_BYTES))]
    pub title: Option<String>,
}

/// What a notification returns: that it was raised, and what the trader will
/// see attributed to whom.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NotifyResult {
    pub channel: String,
    pub raised: bool,
    /// What the interface shows, including the attribution it added.
    pub displayed_text: String,
    /// Present when the channel cannot reach the trader in this build; the
    /// call still says so rather than pretending it was heard.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

/// The trader-visible surface a notification arrives on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotifyChannel {
    Popup,
    Toast,
    Sound,
}

impl NotifyChannel {
    /// The channel's wire name.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Popup => "popup",
            Self::Toast => "toast",
            Self::Sound => "sound",
        }
    }
}

/// A popup waiting to be read, owned by the application and drawn by it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentPopup {
    pub title: String,
    pub message: String,
    /// Who asked for it, shown in the window's own chrome.
    pub author: String,
}

/// A notification: transient and irreversible, it has already been seen or
/// heard. It changes no state a later call depends on.
pub const NOTIFY: Posture = Posture {
    effect: NOTIFY_EFFECT_ID,
    risk_flags: &[USER_INTERRUPT_RISK_FLAG],
    idempotency: IdempotencyPolicy::Forbidden,
    persistence: EffectPersistence::Transient,
    reversible: false,
    ..DURABLE
};

/// A notification that makes a sound.
pub const AUDIBLE: Posture = Posture {
    risk_flags: &[USER_INTERRUPT_RISK_FLAG, AUDIBLE_OUTPUT_RISK_FLAG],
    ..NOTIFY
};

/// A notification capability behind `permissions`.
#[must_use]
pub const fn notification(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    permissions: &'static [&'static str],
    posture: Posture,
) -> Spec {
    Spec {
        id,
        module: NOTIFY_MODULE_ID,
        title,
        description,
        permissions,
        stale_input_safety: Some(
            "A notification changes no state a later call depends on; a stale caller interrupts once and is attributed.",
        ),
        posture,
        pagination: None,
    }
}

/// The owner test that journals a notification with its message.
pub const NOTIFY_TEST: &str = "a_popup_carries_the_default_title_and_the_interfaces_attribution";
/// How a client reconciles an interrupted notification.
///
/// `retry_matrix` joins every family's rows into one table; a row belongs
/// here, beside the capability it reconciles.
pub const READBACKS: &[Readback] = &[
    journal(
        "notify.popup",
        Forbidden,
        NOTIFICATION_EVENT_KIND,
        "payload.message",
        "an event after the pre-call cursor carries the call's own `message`; send one unique to the call",
        &[NOTIFY_TEST, EVERY_FORBIDDEN_TEST],
    ).replays(1, Expect::Stays, r#"{"message": "keyed"}"#),
    journal(
        "notify.sound",
        Forbidden,
        NOTIFICATION_EVENT_KIND,
        "payload.message",
        "an event after the pre-call cursor carries the call's own `message`; send one unique to the call",
        &[NOTIFY_TEST, EVERY_FORBIDDEN_TEST],
    ).replays(1, Expect::Stays, r#"{"message": "keyed"}"#),
    journal(
        "notify.toast",
        Forbidden,
        NOTIFICATION_EVENT_KIND,
        "payload.message",
        "an event after the pre-call cursor carries the call's own `message`; send one unique to the call",
        &[NOTIFY_TEST, EVERY_FORBIDDEN_TEST],
    ).replays(1, Expect::Stays, r#"{"message": "keyed"}"#),
];
