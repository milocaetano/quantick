//! Observation: folding each frame's transport, report, book and job facts into the tracked state.

use super::{
    BLIP_MS, Book, CONNECTED_HOLD_MS, ConnectionFacts, ConnectionTracker, DATA_FLOWING_MS, Job,
    Link, LinkFacts, PRESS_HOLD_MS, REPORT_ANSWER_MS, SLOT_DELAY_MS, SLOT_HOLD_MS, Stream,
    Transport, Verdict, next_link,
};
use crate::loading::{LoadingTask, LoadingTracker};

impl ConnectionTracker {
    /// Take this frame's facts. Allocates only when the symbol, the report or
    /// the provider's own words changed.
    pub fn observe(&mut self, facts: &ConnectionFacts<'_>, jobs: &LoadingTracker) {
        let now = facts.now_ms;
        self.observed_ms = Some(now);
        self.observe_attach(facts);
        let previous = self.state.link;
        let printed = facts.live_trades > self.live_trades;
        if printed {
            self.state.last_data_at = Some(now);
        }
        self.live_trades = facts.live_trades;
        self.observe_report(facts.verdict, printed);
        self.connected_since =
            (facts.transport == Transport::Connected).then(|| self.connected_since.unwrap_or(now));
        let answered = self.report_superseded
            && self
                .state
                .last_data_at
                .is_some_and(|at| now.saturating_sub(at) < REPORT_ANSWER_MS);
        let link = next_link(
            previous,
            LinkFacts {
                has_transport: facts.has_transport,
                transport: facts.transport,
                failed: matches!(facts.verdict, Verdict::Failed { .. }) && !answered,
                quiet: matches!(facts.verdict, Verdict::Quiet),
                data_flowing: self
                    .state
                    .last_data_at
                    .is_some_and(|at| now.saturating_sub(at) < DATA_FLOWING_MS),
                report_superseded: answered,
                press_holding: now < self.press_hold_until,
                connected_held: self
                    .connected_since
                    .is_some_and(|since| now.saturating_sub(since) >= CONNECTED_HOLD_MS),
            },
        );
        if link == Link::Attempting && previous != Link::Attempting {
            self.attempting_since = now;
            self.before_attempt = previous;
        }
        self.retrying = facts.has_transport && facts.transport != Transport::Connected;
        self.settling = !self.pressed && now.saturating_sub(self.settle_from_ms) < BLIP_MS;
        // Not while offline: a sentence reading `No connection` beside
        // `last connected 0 s ago` is the bug it appears to be.
        if facts.transport == Transport::Connected && link != Link::Offline {
            self.state.last_connected_at = Some(now);
        }
        if link != Link::Offline {
            self.provider_says = None;
        }
        if let Verdict::Failed {
            provider_says: Some(words),
        } = facts.verdict
            && link == Link::Offline
            && self.provider_says.as_deref() != Some(words)
        {
            self.provider_says = Some(words.to_owned());
        }
        self.observe_book(facts.book, link, now);
        self.any_bars = facts.any_bars;
        // Only a tape with no market data at all earns the overlay: a time pane
        // merely awaiting its candles draws nothing.
        let tape_empty = !facts.flow_bars && self.state.last_data_at.is_none();
        self.empty_since =
            (facts.empty_pane && tape_empty).then(|| self.empty_since.unwrap_or(now));
        self.observe_jobs(jobs, link, facts.fraction, now);
        let attempt_shown = self.pressed || now.saturating_sub(self.attempting_since) >= BLIP_MS;
        self.state.link = link;
        self.state.feed = match link {
            Link::Live | Link::Quiet | Link::NoTransport => Stream::Ok,
            Link::Attempting if attempt_shown => Stream::Connecting,
            // A blip: what the dots last said stands.
            Link::Attempting => self.state.feed,
            Link::Offline => Stream::Idle,
        };
        self.state.trades = match link {
            Link::Live | Link::NoTransport => {
                if facts.any_bars || self.state.last_data_at.is_some() {
                    Stream::Ok
                } else {
                    Stream::Idle
                }
            }
            Link::Attempting if attempt_shown => Stream::Connecting,
            Link::Attempting => self.state.trades,
            Link::Offline | Link::Quiet => Stream::Idle,
        };
    }

    fn observe_attach(&mut self, facts: &ConnectionFacts<'_>) {
        let now = facts.now_ms;
        let new_symbol = self.symbol != facts.symbol;
        let new_timeline = new_symbol || self.timeline_generation != facts.timeline_generation;
        if new_symbol {
            facts.symbol.clone_into(&mut self.symbol);
        }
        if new_timeline {
            self.timeline_generation = facts.timeline_generation;
            // A latch, and every date, is about the timeline it was seen on.
            self.state.link = Link::Attempting;
            self.before_attempt = Link::Attempting;
            self.attempting_since = now;
            self.settle_from_ms = now;
            self.connected_since = None;
            self.pressed = false;
            self.press_hold_until = i64::MIN;
            self.state.last_connected_at = None;
            self.state.last_data_at = None;
            self.state.feed = Stream::Idle;
            self.state.trades = Stream::Idle;
            self.provider_says = None;
            self.standing_report = None;
            self.report_superseded = false;
            self.empty_since = None;
            self.live_trades = facts.live_trades;
        }
        if self.attached_ms != Some(facts.attached_ms) {
            let respawn = self.attached_ms.is_some() && !new_timeline;
            self.attached_ms = Some(facts.attached_ms);
            self.settle_from_ms = now;
            self.attempting_since = now;
            self.pressed = respawn;
            if respawn {
                self.press_hold_until = now.saturating_add(PRESS_HOLD_MS);
            }
        } else if self.pressed
            && now >= self.press_hold_until
            && self.state.link != Link::Attempting
        {
            self.pressed = false;
        }
    }

    /// Whether a print has answered the report now standing. A report first
    /// seen on this frame is new, whatever printed beside it: a feed's last
    /// print and its dying words can share a frame.
    fn observe_report(&mut self, verdict: Verdict<'_>, printed: bool) {
        let Verdict::Failed { provider_says } = verdict else {
            self.standing_report = None;
            self.report_superseded = false;
            return;
        };
        let standing = self
            .standing_report
            .as_ref()
            .is_some_and(|words| words.as_deref() == provider_says);
        if standing {
            self.report_superseded |= printed;
        } else {
            self.standing_report = Some(provider_says.map(str::to_owned));
            self.report_superseded = false;
        }
    }

    fn observe_book(&mut self, raw: Book, link: Link, now: i64) {
        // Nothing is trying while the feed itself is offline.
        let raw = if link == Link::Offline && raw == Book::Connecting {
            Book::Idle
        } else {
            raw
        };
        if raw != self.book_raw {
            self.book_raw = raw;
            self.book_raw_since = now;
        }
        // Coming good is news at once; going away waits out a blip.
        if raw.is_settled_ok() || now.saturating_sub(self.book_raw_since) >= BLIP_MS {
            self.book_shown = raw;
        }
        self.state.book = self.book_shown;
    }

    fn observe_jobs(&mut self, jobs: &LoadingTracker, link: Link, fraction: Option<f32>, now: i64) {
        self.any_job = jobs.any_active();
        let mut newest: Option<(LoadingTask, i64)> = None;
        for task in LoadingTask::ALL {
            let started = &mut self.job_started[task.index()];
            // A book cannot be syncing over a feed that is offline: the capture's
            // own "connecting" outlives the transport it was waiting on.
            let stale = task == LoadingTask::BookSync && link == Link::Offline;
            if !jobs.is_active(task) || stale {
                *started = None;
                continue;
            }
            let since = *started.get_or_insert(now);
            if now.saturating_sub(since) >= SLOT_DELAY_MS
                && newest.is_none_or(|(_, latest)| since >= latest)
            {
                newest = Some((task, since));
            }
        }
        let shown = self.state.current_job.map(|job| job.task);
        let wanted = newest.map(|(task, _)| task);
        if wanted == shown {
            if let Some(job) = &mut self.state.current_job {
                job.fraction = fraction.filter(|_| job.task == LoadingTask::BarRebuild);
            }
            return;
        }
        // What is named stays long enough to read; what replaces it is the
        // most recent job, one at a time.
        if shown.is_some() && now.saturating_sub(self.job_shown_since) < SLOT_HOLD_MS {
            return;
        }
        self.job_shown_since = now;
        self.state.current_job = wanted.map(|task| Job {
            task,
            fraction: fraction.filter(|_| task == LoadingTask::BarRebuild),
        });
    }
}
