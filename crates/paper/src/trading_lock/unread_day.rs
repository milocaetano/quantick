//! A saved day that is there but does not read ([`super::store::DAY_FILE`]).
//!
//! Contract: a missing file is no day, said nowhere. One that does not read
//! is said ([`super::LockReport::day_unread`]) and never written over while
//! it may still read: nothing is saved over it, and the closes counted
//! meanwhile are kept. The host reads it again beside the frame
//! ([`super::store::HostedLock::day_to_read`]) and hands back what it found
//! ([`DayRead`]). A day that reads takes those closes in order, as if it had
//! read at the start, and keeps every lock either day held. A damaged one is
//! kept aside first and its place is free. From the next session date it is
//! an earlier day's: nothing waits on it, and it is kept aside too. No order waits on any of this.

use std::path::PathBuf;

use quantick_trading::ClosedTrade;
use rust_decimal::Decimal;

use super::store;
use super::{ClockTime, LockDay, RouteAsset, TradingLock};
use crate::error::PaperError;

/// What a route's ledger counts.
#[derive(Debug, Clone)]
pub(super) enum Counted {
    Close(ClosedTrade),
    /// Points no round trip carries.
    Points(Decimal),
}

/// Counted while the saved day did not read: the ledger's key, what, and
/// the time and local time of day told then.
pub(super) type Since = Vec<(String, Counted, i64, ClockTime)>;

/// One more read of the saved day, holding all it needs to run on any thread.
#[derive(Debug)]
pub struct DayRetry {
    pub(super) day: PathBuf,
    pub(super) wait: PathBuf,
    /// Stamps the copy of a damaged file.
    pub(super) now_ms: i64,
}

/// What a [`DayRetry`] found.
#[derive(Debug)]
pub enum DayRead {
    /// The day, and whether an agent's loosening waits on it.
    Read(Box<LockDay>, bool),
    /// It will never read: gone, or damaged and kept aside. Its place is free.
    Lost(String),
    /// It is still there and does not read.
    Unread(String),
}

impl DayRetry {
    /// Read the saved day; a damaged one is kept aside first.
    #[must_use]
    pub fn read(&self) -> DayRead {
        let path = self.day.display();
        match store::read_day(&self.day) {
            Ok(Some(day)) => {
                let waits = store::waits(&self.wait, &day);
                DayRead::Read(Box::new(day), waits)
            }
            Ok(None) => DayRead::Lost(format!("{path}: it is no longer there")),
            Err(PaperError::Unreadable(why)) => match store::keep_aside(&self.day, self.now_ms) {
                Ok(()) => DayRead::Lost(format!("{path}: {why}; a copy was kept beside it")),
                Err(error) => DayRead::Unread(format!("{path}: {why}; {error}")),
            },
            Err(error) => DayRead::Unread(format!("{path}: {error}")),
        }
    }
}

impl TradingLock {
    /// The saved day does not read for `why`: keep what is counted from now
    /// on until it does.
    pub(super) fn day_does_not_read(&mut self, why: &str) {
        self.day_unread = Some(format!(
            "{why}; Quantick tries again every few seconds, and until it reads \
             no loss or lock since the start is saved"
        ));
        self.since.get_or_insert_default();
    }

    /// Take what another read of the saved day found, unless a new session
    /// date made it yesterday's meanwhile.
    pub(super) fn join_day(&mut self, read: DayRead) {
        if self.since.is_none() {
            return;
        }
        match read {
            DayRead::Unread(why) => self.day_does_not_read(&why),
            DayRead::Lost(why) => {
                self.day_unread = Some(why);
                self.since = None;
                self.changed = true;
            }
            DayRead::Read(day, waits) => self.resume(*day, waits),
        }
    }

    /// `saved` read late: count on it what was counted since the start. The
    /// stricter of each rule and every lock of both days stand.
    fn resume(&mut self, mut saved: LockDay, waits: bool) {
        let since = self.since.take().unwrap_or_default();
        self.day_unread = None;
        self.changed = true;
        if let Some(day) = self.day.take() {
            if saved.session_date < day.session_date {
                self.day = Some(day);
                return;
            }
            saved.rules = saved.rules.strictest(&day.rules);
            for (key, counted, now_ms, time) in since {
                // The cutoff was judged at every tell before this.
                saved.trip_cutoff(time);
                let rules = saved.rules.for_asset(RouteAsset::asset_of(&key)).clone();
                let ledger = saved.routes.entry(key).or_default();
                ledger.count(&rules, &counted, now_ms);
            }
            for (key, ledger) in day.routes {
                saved.routes.entry(key).or_default().keep_locks_of(ledger);
            }
            saved.killed |= day.killed;
        }
        self.wait |= waits;
        self.day = Some(saved);
        self.trip_cutoff();
    }
}
