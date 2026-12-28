//! Which trading lock this account answers to, and the day of a recording.
//!
//! Contract: a chart playing a recording judges its simulator's orders by a
//! lock of its own (`trading_lock/replay.rs`), from the moment the recording
//! becomes the source until another source replaces it. Its broker, if one is
//! attached, stays the host's lock's. The time told to it is that of the
//! prints: nothing passes while the recording is paused or waits for its next
//! print, whatever its speed. A jump back starts its day again at the first
//! print told after it; a jump ahead goes on with the same day, a pause running
//! included. Closes the jump itself forces belong to the day left.

use quantick_engine::civil::{CivilDate, TzOffset};
use quantick_sim::history::SessionSource;

use super::PaperAccount;
use crate::route::Route;
use crate::trading_lock::{ClockTime, LockHandle, LockSeat};

/// The recording's lock, while one plays.
#[derive(Default)]
pub(super) struct ReplayLock {
    seat: Option<LockSeat>,
    /// The day before a jump, until the next print says which way it went.
    left: Option<LockSeat>,
    zone: TzOffset,
}

impl PaperAccount {
    /// The time zone the trader reads, which says a recording's session date
    /// and local time as it does the live day's.
    pub fn set_lock_zone(&mut self, zone: TzOffset) {
        self.replay_lock.zone = zone;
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
        self.replay_lock.left = Some(seat).filter(|_| told);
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
        let (date, time) = (
            CivilDate::from_ms(now_ms, zone),
            ClockTime::from_ms(now_ms, zone),
        );
        seat.handle().tell(now_ms, date, time);
    }
}

#[cfg(test)]
#[path = "replay_lock_tests.rs"]
mod tests;
