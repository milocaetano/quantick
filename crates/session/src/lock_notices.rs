//! What the lock scripts said and asked about one chart's orders, as the strip at
//! its top shows it.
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
//! - **One question at a time**, for as long as it says. Another is not asked
//!   while one stands, nor is the same one of the same lock within
//!   [`ASK_AGAIN_AFTER`]. Out of time, seen or not, it counts as a no.
//!   The message said with it stands above it as long as it does, whatever stood
//!   there; another shows in its place for [`MESSAGE_FOR`].
//! - **On the chart that sent the order**, whichever has the focus by then
//!   ([`LockNotices::chart`]). A message beside a question goes where that stands.
//! - **About one market and account on one lock's day**: on another, everything is
//!   forgotten, and a question that stood was not answered. So a yes never carries
//!   from the account it was asked on to another.
//!
//! Told the time: the machine's, also while a recording plays, as these are the
//! trader's seconds. It comes as the monotonic instant and UTC milliseconds.

use std::time::{Duration, Instant};

use quantick_paper::plugin_api::notices::{Message, YesNo};
use quantick_paper::trading_lock::LockHandle;

/// How long a message shows.
pub const MESSAGE_FOR: Duration = Duration::from_secs(8);

/// How long until a lock may ask the same question again.
pub const ASK_AGAIN_AFTER: Duration = Duration::from_secs(60);

/// A message and how often it was said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub message: Message,
    pub times: u32,
    /// When it was last said, UTC milliseconds.
    pub at_ms: i64,
    /// The id of the chart whose order it was said about.
    chart: Option<u64>,
}

/// The words of one chart. See the module docs.
#[derive(Debug, Default)]
pub struct LockNotices {
    /// The market with its account, and the day they are about.
    about: Option<(String, Option<LockHandle>)>,
    shown: Option<(Said, Instant)>,
    waiting: Vec<Said>,
    question: Option<Standing>,
    /// By lock and id, when it was asked: those of the last [`ASK_AGAIN_AFTER`].
    asked: Vec<(String, String, Instant)>,
    /// When [`Self::tick`] was called last.
    now: Option<Instant>,
    /// See [`Self::from_chart`].
    from: Option<u64>,
}

/// The question that stands.
#[derive(Debug)]
struct Standing {
    asks: YesNo,
    until: Instant,
    /// The day of the lock that asked.
    day: LockHandle,
    /// The id of the chart whose order it was asked about.
    chart: Option<u64>,
    asked: Instant,
    /// The message said with it.
    said: Option<Said>,
}

impl LockNotices {
    /// The message to show now.
    #[must_use]
    pub fn message(&self) -> Option<&Said> {
        let own = || self.question.as_ref()?.said.as_ref();
        self.shown.as_ref().map(|(said, _)| said).or_else(own)
    }

    /// The question that stands, and the whole seconds left to answer it.
    #[must_use]
    pub fn question(&self) -> Option<(&YesNo, u64)> {
        let Standing { asks, until, .. } = self.question.as_ref()?;
        let left = until.saturating_duration_since(self.now?);
        Some((asks, left.as_millis().div_ceil(1_000).try_into().ok()?))
    }

    /// What is heard and asked from here on is about orders of the chart with the
    /// id `chart`; `None` when no chart sent them.
    pub fn from_chart(&mut self, chart: Option<u64>) {
        self.from = chart;
    }

    /// The id of the chart that sent the order the strip is about.
    #[must_use]
    pub fn chart(&self) -> Option<u64> {
        match &self.question {
            Some(asked) => asked.chart,
            None => self.message()?.chart,
        }
    }

    /// The chart trades `market`, its symbol and account, on the day `day` keeps,
    /// and it is `now`. Answers
    /// the question that ended without an answer, and the day it was asked on.
    pub fn tick(
        &mut self,
        market: &str,
        day: Option<&LockHandle>,
        now: Instant,
    ) -> Option<(YesNo, LockHandle)> {
        let mut ended = None;
        self.now = Some(now);
        let same_day = |known: Option<&LockHandle>| match (known, day) {
            (Some(known), Some(day)) => known.same(day),
            (known, day) => known.is_none() && day.is_none(),
        };
        let about = self.about.as_ref();
        if !about.is_some_and(|(known, on)| known == market && same_day(on.as_ref())) {
            ended = self.question.take();
            *self = Self {
                about: Some((market.to_owned(), day.cloned())),
                now: self.now,
                from: self.from,
                ..Self::default()
            };
        }
        let since = |at| now.saturating_duration_since(at);
        self.asked.retain(|(.., at)| since(*at) < ASK_AGAIN_AFTER);
        if self
            .question
            .as_ref()
            .is_some_and(|asked| asked.until <= now)
        {
            ended = self.end_question();
        }
        let over = |at| since(at) >= MESSAGE_FOR;
        if self.shown.as_ref().is_some_and(|(_, at)| over(*at)) {
            self.shown = None;
        }
        if self.shown.is_none() && self.question.is_none() {
            let next = self.waiting.iter().enumerate();
            let next = next.max_by_key(|(_, said)| said.message.level);
            if let Some(at) = next.map(|(at, _)| at) {
                self.shown = Some((self.waiting.remove(at), now));
            }
        }
        ended.map(|asked| (asked.asks, asked.day))
    }

    /// A lock asks `asks` at `now`; whether it stands. Call [`Self::tick`] first.
    pub fn ask(&mut self, asks: YesNo, now: Instant) -> bool {
        let known = |(by, id, _): &(String, String, Instant)| *by == asks.by && *id == asks.id;
        let Some((_, Some(day))) = &self.about else {
            return false;
        };
        if self.question.is_some() || self.asked.iter().any(known) {
            return false;
        }
        (self.asked).push((asks.by.clone(), asks.id.clone(), now));
        self.question = Some(Standing {
            until: now + Duration::from_secs(asks.seconds.into()),
            day: day.clone(),
            chart: self.from,
            asked: now,
            said: None,
            asks,
        });
        true
    }

    /// Take the question `id`, which the trader of `market` answered, and the day it
    /// was asked on; `None` when it does not stand, or no longer.
    pub fn take_question(&mut self, id: &str, market: &str) -> Option<(YesNo, LockHandle)> {
        let (about, _) = self.about.as_ref()?;
        let stands = self.question.as_ref()?.asks.id == id && about == market;
        let asked = stands.then(|| self.end_question())??;
        Some((asked.asks, asked.day))
    }

    /// The question leaves; the message said with it gets the rest of its time.
    fn end_question(&mut self) -> Option<Standing> {
        let mut asked = self.question.take()?;
        if self.shown.is_none() {
            self.shown = asked.said.take().map(|said| (said, asked.asked));
        }
        Some(asked)
    }

    /// `message` was said at `now`, which is `at_ms`. Call [`Self::tick`] first.
    pub fn hear(&mut self, message: Message, now: Instant, at_ms: i64) {
        let level = message.level;
        let mut said = Said {
            message,
            times: 1,
            at_ms,
            chart: self.from,
        };
        if let Some(asked) = &mut self.question {
            let again = |own: &Said| own.message == said.message;
            let repeats = asked.said.as_ref().is_some_and(again);
            if repeats || (asked.said.is_none() && asked.asked == now) {
                let before = self.shown.take().map(|(before, _)| before);
                let own = asked.said.take().or(before).filter(again);
                said.times += own.map_or(0, |own| own.times);
                asked.said = Some(said);
                return;
            }
        }
        match &mut self.shown {
            Some((shown, since)) if shown.message == said.message => {
                (shown.times, shown.at_ms, *since) = (shown.times + 1, at_ms, now);
                shown.chart = said.chart;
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

/// The question every test of the strip asks: a pause of 15 minutes, for 30 s.
#[cfg(any(test, feature = "test-support"))]
#[must_use]
pub fn pause_question() -> YesNo {
    YesNo {
        by: "risk.js".to_owned(),
        id: "pause".to_owned(),
        text: "Pause for 15 minutes?".to_owned(),
        seconds: 30,
        yes: "Pause".to_owned(),
        no: "Not now".to_owned(),
        on_yes: quantick_paper::plugin_api::notices::Tighten::Pause { minutes: 15 },
    }
}

#[cfg(test)]
#[path = "lock_notices_tests.rs"]
mod tests;
