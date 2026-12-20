//! How busy the book worker is: its busy time by stage and its depth traffic
//! over the newest closed one-second window.
//!
//! Contract: measurement only. The worker's own clock stamps every call, so
//! this module reads none and a recording changes no behaviour. A window
//! opens at the first reading and closes at the first reading one second
//! later; the closed one stays reported until the next closes, so an idle
//! worker keeps its last reading.

use std::time::{Duration, Instant};

/// How long a window stays open before it is reported.
pub const DUTY_WINDOW: Duration = Duration::from_secs(1);

/// The worker stages whose busy time a window sums.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DutyStage {
    /// A settled-half rebuild.
    Settled,
    /// A live-half rebuild.
    Live,
    /// A fold of the tape held in the past, its book read apart.
    HeldTape,
    /// A read of the held tape's book.
    HeldBook,
}

/// One closed window: counts and busy microseconds over `window_us`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DutyReading {
    pub window_us: u64,
    pub settled_us: u64,
    pub live_us: u64,
    pub held_tape_us: u64,
    pub held_book_us: u64,
    /// Depth updates the worker received.
    pub received: u64,
    /// Depth updates a published frame has covered since they arrived.
    pub projected: u64,
}

/// The open window and the newest closed one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DutyCycle {
    started: Option<Instant>,
    open: DutyReading,
    /// Received and not yet covered by a frame; survives a window closing.
    unprojected: u64,
    pub last: Option<DutyReading>,
}

impl DutyCycle {
    /// Close the open window when one second has passed at `at`.
    fn roll(&mut self, at: Instant) {
        match self.started {
            None => self.started = Some(at),
            Some(started) if at.saturating_duration_since(started) >= DUTY_WINDOW => {
                let micros = at.saturating_duration_since(started).as_micros();
                self.open.window_us = u64::try_from(micros).unwrap_or(u64::MAX);
                self.last = Some(std::mem::take(&mut self.open));
                self.started = Some(at);
            }
            Some(_) => {}
        }
    }

    /// `spent` of busy time in `stage`, finished at `at`.
    pub fn busy(&mut self, stage: DutyStage, at: Instant, spent: Duration) {
        self.roll(at);
        let micros = u64::try_from(spent.as_micros()).unwrap_or(u64::MAX);
        let slot = match stage {
            DutyStage::Settled => &mut self.open.settled_us,
            DutyStage::Live => &mut self.open.live_us,
            DutyStage::HeldTape => &mut self.open.held_tape_us,
            DutyStage::HeldBook => &mut self.open.held_book_us,
        };
        *slot = slot.saturating_add(micros);
    }

    /// One depth update received at `at`.
    pub fn received(&mut self, at: Instant) {
        self.roll(at);
        self.open.received = self.open.received.saturating_add(1);
        self.unprojected = self.unprojected.saturating_add(1);
    }

    /// A frame published at `at` covers every update received so far.
    pub fn projected(&mut self, at: Instant) {
        self.roll(at);
        self.open.projected = self.open.projected.saturating_add(self.unprojected);
        self.unprojected = 0;
    }
}

#[cfg(test)]
#[path = "duty_cycle_tests.rs"]
mod tests;
