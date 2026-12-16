//! The sounds the platform makes.
//!
//! Two kinds of sound, one door. The platform's own attention sounds are
//! what quantick has always used: the operating system owns mixing,
//! devices and the user's sound scheme, and a build whose platform has none
//! says so rather than pretending the alert was heard. The alarm clips are
//! the trader's own library — twenty-seven recordings shipped inside the
//! binary ([`library`]) — for an alarm whose whole job is to be recognised
//! across a room. Those play through the default output device
//! ([`quantick_platform::sound`]), which is the one thing the system beep
//! could never offer: a sound long enough, and distinct enough, to say
//! *which* region spoke.
//!
//! What plays is a [`Cue`]: which [`AlertSound`], and for how long
//! ([`PlayLength`]). The length is the trader's knife — a rainforest that
//! runs for a minute is an alarm that has outstayed its news, so a preset
//! says "five seconds of it" and the clip is cut there. Where the cue
//! *goes* is a port ([`AlertSink`]). The shipped implementation is the
//! [`Speaker`]; the tests use a recorder, which is how the alarm's
//! decisions are asserted without a build machine making noise.
//!
//! Nothing in here knows what a strategy is. The signal alarm is one
//! consumer, the annotate tier's `notify.sound` is another, and the next
//! thing that wants the trader's ear — a price alert, a feed that dropped —
//! builds a [`Cue`] and hands it to the same sink.

mod library;

use quantick_platform::sound::{self, BeepStyle};

use quantick_alerts::delivery::AlertSink;
use quantick_strategy::sound::{AlertSound, ClipId, Cue, PlayLength};

/// The shipped sink: platform sounds through the operating system, library
/// clips through the default output device, whose opening and retry
/// [`sound::Speaker`] owns.
#[derive(Default)]
pub struct Speaker(sound::Speaker);

impl AlertSink for Speaker {
    fn play(&mut self, cues: &[Cue]) -> Result<(), &'static str> {
        let mut first_failure: Option<&'static str> = None;
        let mut clips: Vec<sound::Clip> = Vec::with_capacity(cues.len());
        for cue in cues {
            let style = match cue.sound {
                AlertSound::Clip(id) => {
                    clips.push(clip(id, cue.length));
                    continue;
                }
                AlertSound::Information => BeepStyle::Asterisk,
                AlertSound::Question => BeepStyle::Question,
                AlertSound::Exclamation => BeepStyle::Exclamation,
                AlertSound::Critical => BeepStyle::Hand,
                AlertSound::Beep => BeepStyle::Simple,
            };
            if let Err(reason) = sound::beep(style) {
                first_failure.get_or_insert(reason);
            }
        }
        if clips.is_empty() {
            // The newest signal is a beep: a clip still running from an
            // older one would bury it, and its news is already old.
            self.0.stop();
        } else if let Err(reason) = self.0.play(&clips) {
            first_failure.get_or_insert(reason);
        }
        first_failure.map_or(Ok(()), Err)
    }

    fn warm_up(&mut self, cue: Cue) {
        if cue.sound.can_be_cut() {
            self.0.warm_up();
        }
    }
}

/// The shipped recording `id` names, cut where `length` says.
fn clip(id: ClipId, length: PlayLength) -> sound::Clip {
    sound::Clip {
        name: id.clip().token,
        bytes: library::bytes(id),
        cap: match length {
            PlayLength::Whole => None,
            PlayLength::Capped(duration) => Some(duration),
        },
    }
}

/// The second implementation of [`AlertSink`]: one that records instead of
/// playing.
///
/// It exists so the alarm's behaviour — which sound, how long, how often,
/// and on which bars — is asserted by tests rather than by a person
/// listening. Shared so a test can hand the app a sink and still read what
/// the app played through it — the sink itself disappears into a `Box<dyn
/// AlertSink>` the moment it is installed.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default, Clone)]
pub struct RecordingAlerts {
    pub played: std::rc::Rc<std::cell::RefCell<Vec<Cue>>>,
    pub warmed: std::rc::Rc<std::cell::RefCell<Vec<Cue>>>,
}

#[cfg(any(test, feature = "test-support"))]
impl RecordingAlerts {
    /// What has been played so far, in order, batches flattened.
    pub fn cues(&self) -> Vec<Cue> {
        self.played.borrow().clone()
    }

    /// The sounds alone, for a test that does not care how long they ran.
    pub fn sounds(&self) -> Vec<AlertSound> {
        self.cues().into_iter().map(|cue| cue.sound).collect()
    }

    /// What the app asked to be ready for, in order.
    pub fn warmed_up(&self) -> Vec<Cue> {
        self.warmed.borrow().clone()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl AlertSink for RecordingAlerts {
    fn play(&mut self, cues: &[Cue]) -> Result<(), &'static str> {
        self.played.borrow_mut().extend_from_slice(cues);
        Ok(())
    }

    fn warm_up(&mut self, cue: Cue) {
        self.warmed.borrow_mut().push(cue);
    }
}

#[cfg(test)]
mod tests;
