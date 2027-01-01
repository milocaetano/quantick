//! Which trading lock this account answers to, and the day of a recording.
//!
//! Contract: a chart playing a recording judges its simulator's orders by a
//! lock of its own (`trading_lock/replay.rs`), from the moment the recording
//! becomes the source until another source replaces it. Its broker, if one is
//! attached, stays the host's lock's. The time told to it is that of the
//! prints: nothing passes while the recording is paused or waits for its next
//! print, whatever its speed. Its session date is the recorded day
//! ([`RecordedDay`]) from that day's first print on, across local midnight
//! too; a print before it, of the day joined in front, has its own local
//! date. The hour stays the print's local one, and a cutoff ends at local
//! midnight within the recorded day too. A jump back starts its day
//! again at the first print told after it; a jump ahead goes on with the same
//! day, a pause running included. Closes the jump itself forces belong to the
//! day left.
//! A hand lock or kill switch pressed while the chart still stands on the day
//! joined in front belongs to that day: it ends when the recorded day's first
//! print plays.

use quantick_engine::civil::{CivilDate, TzOffset};
use quantick_sim::history::SessionSource;

use super::PaperAccount;
use crate::route::Route;
use crate::trading_lock::{ClockTime, LockHandle, LockSeat};

/// The day a recording is of: when its first print of that day was made, and
/// the date it is named for. One with no name takes that print's local date.
pub type RecordedDay = (i64, Option<CivilDate>);

/// The recording's lock, while one plays.
#[derive(Default)]
pub(super) struct ReplayLock {
    seat: Option<LockSeat>,
    /// The day before a jump, until the next print says which way it went.
    left: Option<LockSeat>,
    zone: TzOffset,
    day: Option<RecordedDay>,
}

impl PaperAccount {
    /// The time zone the trader reads, which says a recording's session date
    /// and local time as it does the live day's.
    pub fn set_lock_zone(&mut self, zone: TzOffset) {
        self.replay_lock.zone = zone;
    }

    /// The day the recording playing here is of; `None` while none plays.
    pub fn set_recorded_day(&mut self, day: Option<RecordedDay>) {
        self.replay_lock.day = day;
    }

    /// The host's lock, whose day is the live one, also while this chart
    /// plays a recording.
    #[must_use]
    pub fn host_lock(&self) -> Option<&LockHandle> {
        self.lock.as_ref().map(LockSeat::handle)
    }

    /// The lock that judges `route` on this chart: a recording's own on the
    /// simulator while one plays, else the host's.
    #[must_use]
    pub fn lock_on(&self, route: Route) -> Option<&LockHandle> {
        self.seat_on(route).map(LockSeat::handle)
    }

    pub(super) fn seat_on(&self, route: Route) -> Option<&LockSeat> {
        let replay = (self.replay_lock.seat.as_ref()).filter(|_| !route.is_broker());
        replay.or(self.lock.as_ref())
    }

    /// The source changed: a recording gets a lock of its own, with nothing
    /// on its day yet.
    pub(super) fn renew_replay_lock(&mut self) {
        (self.replay_lock.seat, self.replay_lock.left) = (None, None);
        self.follow_host_lock();
    }

    /// Keep the recording's lock under the host's rules, opening it while a
    /// recording plays without one.
    pub(super) fn follow_host_lock(&mut self) {
        let Some(host) = self.lock.as_ref().map(LockSeat::handle) else {
            return;
        };
        if self.session_source != SessionSource::Replay {
            return;
        }
        if let Some(seat) = &self.replay_lock.seat {
            seat.handle().follow(host);
            return;
        }
        self.replay_lock.seat = Some(host.for_replay().seat());
        let _ = self.told_lock();
    }

    /// The recording jumped, its position closed: which way, the print it
    /// lands on says ([`Self::replay_landed`]).
    pub(super) fn replay_jumped(&mut self) {
        let Some(seat) = self.replay_lock.seat.take() else {
            return;
        };
        // Told nothing since the last jump, which landed before the first
        // print: that one was back.
        let told = seat.handle().told_ms().is_ok();
        self.replay_lock.left = told.then_some(seat);
        self.follow_host_lock();
    }

    /// The market time of the last print before where a jump lands.
    pub(super) fn replay_landed(&mut self, now_ms: i64) {
        if let Some(left) = self.replay_lock.left.take()
            && left.handle().told_ms().is_ok_and(|told| told <= now_ms)
        {
            self.replay_lock.seat = Some(left);
            self.follow_host_lock();
            // It was put aside with what the position the jump closed stood at.
            let _ = self.told_lock();
        }
        self.replay_played(now_ms);
    }

    /// The market time of a print about to be played.
    pub(super) fn replay_played(&mut self, now_ms: i64) {
        // No print was landed on: the jump was to before the first one.
        self.replay_lock.left = None;
        let Some(seat) = &self.replay_lock.seat else {
            return;
        };
        let zone = self.replay_lock.zone;
        let local = CivilDate::from_ms(now_ms, zone);
        let date = match self.replay_lock.day {
            Some((from_ms, named)) if now_ms >= from_ms => {
                let told = seat.handle().told_ms();
                if told.is_ok_and(|told| CivilDate::from_ms(told, zone) < local) {
                    seat.handle().lift_cutoffs();
                }
                named.unwrap_or_else(|| CivilDate::from_ms(from_ms, zone))
            }
            _ => local,
        };
        seat.handle()
            .tell(now_ms, date, ClockTime::from_ms(now_ms, zone));
    }
}

#[cfg(test)]
#[path = "replay_lock_tests.rs"]
mod tests;
