//! A frame's alert delivery, decided headless: which fired events reach the
//! trader, as what, and the outcome each records. The window maps each
//! [`Notice`] onto its toast and popup lanes and reads no rule of its own.
use super::AlertRuntime;
use crate::script_alarms::{Raised, ScriptAlarmEntry};
use quantick_alerts::DeliveryOutcome;
use quantick_alerts::delivery::AlertState;
use quantick_alerts::sound::Cue;

/// What the window shows for one delivery, in emission order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Toast(String),
    Popup {
        title: String,
        message: String,
    },
    /// A popup no later one covers until the trader dismisses it.
    Held(HeldNotice),
}

/// The popup of [`Notice::Held`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldNotice {
    pub title: String,
    pub message: String,
    pub kind: HeldKind,
}

/// The two held popups; each keeps its own place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeldKind {
    /// The trading lock's close; an `update` only changes the one shown.
    LockClose { update: bool },
    /// The positions the lock no longer watches, by key: dismissing it covers
    /// those, and an empty list takes it away.
    Unwatched { positions: Vec<String> },
}

/// One frame's script alarms, recorded for the journal, and its notices.
#[derive(Debug, Default, PartialEq)]
pub struct FrameDelivery {
    pub scripts: Vec<ScriptAlarmEntry>,
    pub notices: Vec<Notice>,
}

impl AlertRuntime {
    /// Record the script alarms `raised` at `utc_ms`, ring them when the gate
    /// lets them at `mono_ms`, then [`Self::deliver`] with the strategy cues
    /// first. The ring's toast leads the notices.
    pub fn deliver_frame(
        &mut self,
        audio: &mut AlertState,
        raised: impl IntoIterator<Item = Raised>,
        strategy_cues: impl IntoIterator<Item = Cue>,
        utc_ms: i64,
        mono_ms: u64,
    ) -> FrameDelivery {
        let scripts = self.script_alarms.record(raised, utc_ms);
        let ring = self.script_alarms.ring(mono_ms);
        let script_cue = ring.as_ref().map(|_| Cue::default());
        let mut notices: Vec<Notice> = ring.into_iter().map(Notice::Toast).collect();
        notices.extend(self.deliver(audio, strategy_cues.into_iter().chain(script_cue)));
        FrameDelivery { scripts, notices }
    }

    /// Consume the bounded events and play `cues` beside their own sounds.
    /// The firing is persisted before any irreversible notification; an
    /// unpersisted event notifies nothing and records `Failed`.
    pub fn deliver(
        &mut self,
        audio: &mut AlertState,
        cues: impl IntoIterator<Item = Cue>,
    ) -> Vec<Notice> {
        let mut notices = Vec::new();
        let persisted = self.events.is_empty() || self.flush().is_ok();
        let events: Vec<_> = self.events.drain().collect();
        let alert_cues = events.iter().filter(|_| persisted);
        let alert_cues = alert_cues.filter_map(|event| event.spec.notification.cue());
        if let Some(message) = audio.play_pending(cues.into_iter().chain(alert_cues)) {
            notices.push(Notice::Toast(message));
        }
        if events.is_empty() && self.error.is_none() {
            return notices;
        }
        // The sink reports one aggregate result. A failed batch cannot
        // identify which cue failed, so every sound-bearing event is conservative.
        let sound_failed = audio.alert_failure.is_some();
        for event in events {
            let mut outcome = DeliveryOutcome::Failed;
            if persisted {
                let notification = &event.spec.notification;
                outcome = DeliveryOutcome::Delivered;
                if notification.toast {
                    notices.push(Notice::Toast(event.spec.notice()));
                }
                if notification.popup {
                    notices.push(Notice::Popup {
                        title: event.spec.name.clone(),
                        message: event.spec.message.clone(),
                    });
                }
                if notification.sound.is_some() && sound_failed {
                    outcome = DeliveryOutcome::Failed;
                }
            }
            let _ = self.book.record_delivery(event.sequence, outcome);
        }
        if let Err(error) = self.flush() {
            notices.push(Notice::Toast(format!("Alert storage: {error:?}")));
        }
        notices
    }
}
