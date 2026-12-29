//! The lock's own close of a broker position, kept with the day until the
//! broker shows it done.
//!
//! Contract: it is only said, never sent: what is to be sent is known to the
//! run in which the lock fired alone. A later run of the same date says that a
//! close was due and not confirmed. It says so until the next date, whatever
//! the broker lists then: this run did not follow that close.

use super::{AccountFacts, LockHandle, RouteAsset, TradingLock};
use crate::kept_day::CloseDue;

impl LockHandle {
    /// The lock fired on what is open in `symbol` on the account `of`: keep
    /// that until [`Self::close_is_done`].
    pub(crate) fn close_is_due(&self, at: RouteAsset<'_>, symbol: &str, of: Option<&AccountFacts>) {
        let due = CloseDue {
            symbol: symbol.to_owned(),
            account: of.map(|of| format!("{} at {}", of.login, of.server)),
        };
        self.0.borrow_mut().keep_close_due(at, Some(due));
    }

    /// The broker shows nothing left of that close.
    pub(crate) fn close_is_done(&self, at: RouteAsset<'_>) {
        self.0.borrow_mut().keep_close_due(at, None);
    }
}

impl TradingLock {
    fn keep_close_due(&mut self, at: RouteAsset<'_>, due: Option<CloseDue>) {
        let day = self.day.as_mut();
        self.changed |= day.is_some_and(|day| day.kept.close_is_due(&at.key(), due));
    }

    /// Each close of today's that was due before Quantick was closed, in one
    /// sentence. This run's own have their popup.
    pub(super) fn unconfirmed_closes(&self) -> impl Iterator<Item = String> + '_ {
        let day = self.day.iter().filter(|_| self.dated);
        let closes = day.flat_map(|day| day.kept.closes_due());
        let before = closes.filter(|(key, _)| !self.due.contains_key(*key));
        before.map(|(key, due)| {
            let route = key.split(':').next().unwrap_or(key).to_uppercase();
            let of = (due.account.as_ref())
                .map_or_else(String::new, |account| format!(" on account {account}"));
            format!(
                "{route}: the trading lock's close of {}{of} was not confirmed before Quantick was closed. It is not sent again. The position may still be open: check it in the terminal and close it by hand if it is",
                due.symbol
            )
        })
    }
}
