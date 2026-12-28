//! What the lock scripts said of one chart's orders, as the strip at its top
//! shows it.
//!
//! # Contract
//!
//! - **The order is already decided** when a word gets here, and nothing here
//!   reaches one.
//! - **One message at a time**, for [`MESSAGE_FOR`]. The same words again only add
//!   to its count and start its time afresh.
//! - **A weaker one never replaces a stronger one.** It waits, and shows once the
//!   stronger one left; so does one a stronger one took the place of. The newest of
//!   each level waits, the strongest shows first.
//! - **About one market on one lock's day**: on another, everything is forgotten.
//!
//! Told the time: the machine's, also while a recording plays, as these are the
//! trader's seconds. It comes as the monotonic instant and UTC milliseconds.

use std::time::{Duration, Instant};

use quantick_paper::plugin_api::notices::Message;
use quantick_paper::trading_lock::LockHandle;

/// How long a message shows.
pub const MESSAGE_FOR: Duration = Duration::from_secs(8);

/// A message and how often it was said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub message: Message,
    pub times: u32,
    /// When it was last said, UTC milliseconds.
    pub at_ms: i64,
}

/// The words of one chart. See the module docs.
#[derive(Debug, Default)]
pub struct LockNotices {
    /// The market and the day they are about.
    about: Option<(String, Option<LockHandle>)>,
    shown: Option<(Said, Instant)>,
    waiting: Vec<Said>,
}

impl LockNotices {
    /// The message to show now.
    #[must_use]
    pub fn message(&self) -> Option<&Said> {
        self.shown.as_ref().map(|(said, _)| said)
    }

    /// The chart trades `symbol` on the day `day` keeps, and it is `now`.
    pub fn tick(&mut self, symbol: &str, day: Option<&LockHandle>, now: Instant) {
        let same_day = |known: Option<&LockHandle>| match (known, day) {
            (Some(known), Some(day)) => known.same(day),
            (known, day) => known.is_none() && day.is_none(),
        };
        let about = self.about.as_ref();
        if !about.is_some_and(|(known, on)| known == symbol && same_day(on.as_ref())) {
            *self = Self {
                about: Some((symbol.to_owned(), day.cloned())),
                ..Self::default()
            };
        }
        let over = |since: Instant| now.saturating_duration_since(since) >= MESSAGE_FOR;
        if (self.shown.as_ref()).is_some_and(|(_, since)| over(*since)) {
            self.shown = None;
        }
        if self.shown.is_none() {
            let next = self.waiting.iter().enumerate();
            let next = next.max_by_key(|(_, said)| said.message.level);
            if let Some(at) = next.map(|(at, _)| at) {
                self.shown = Some((self.waiting.remove(at), now));
            }
        }
    }

    /// `message` was said at `now`, which is `at_ms`. Call [`Self::tick`] first.
    pub fn hear(&mut self, message: Message, now: Instant, at_ms: i64) {
        let level = message.level;
        let mut said = Said {
            message,
            times: 1,
            at_ms,
        };
        match &mut self.shown {
            Some((shown, since)) if shown.message == said.message => {
                (shown.times, shown.at_ms, *since) = (shown.times + 1, at_ms, now);
            }
            Some((shown, _)) if shown.message.level > level => self.wait(said),
            shown => {
                let waited = self.waiting.iter().position(|w| w.message == said.message);
                if let Some(at) = waited {
                    said.times += self.waiting.remove(at).times;
                }
                let before = shown.replace((said, now));
                if let Some((before, _)) = before.filter(|(old, _)| old.message.level < level) {
                    self.wait(before);
                }
            }
        }
    }

    fn wait(&mut self, mut said: Said) {
        let level = said.message.level;
        if let Some(at) = self.waiting.iter().position(|w| w.message.level == level) {
            let before = self.waiting.remove(at);
            if before.message == said.message {
                said.times += before.times;
            }
        }
        self.waiting.push(said);
    }
}

#[cfg(test)]
#[path = "lock_notices_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "lock_notices_independent_tests.rs"]
mod independent_tests;
