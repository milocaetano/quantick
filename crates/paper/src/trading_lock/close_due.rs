//! The lock's own close of a broker position, kept with the day until the
//! broker shows it done.
//!
//! Contract: it is only said, never sent: what is to be sent is known to the
//! run in which the lock fired alone. A later run of the same date says that a
//! close was due and not confirmed. It says so until the next date, whatever
//! the broker lists then: this run did not follow that close.

use super::{AccountFacts, AccountKey, LockHandle, LockMode, RouteAsset, TradingLock};
use crate::kept_day::CloseDue;

/// The most one told time counts towards a wait for the broker. After a stall
/// the time jumps before the broker's lines are in; the jump is no wait.
pub(crate) const LONGEST_STEP_MS: i64 = 1_000;

impl LockHandle {
    /// [`TradingLock::closes`].
    #[must_use]
    pub fn closes<'a>(&self, at: impl Into<RouteAsset<'a>>) -> bool {
        self.0.borrow().closes(at)
    }

    /// The lock fired on what is open in `symbol` on the account `of`: keep
    /// that until [`Self::close_is_done`].
    pub(crate) fn close_is_due(&self, at: RouteAsset<'_>, symbol: &str, of: Option<&AccountFacts>) {
        let due = CloseDue {
            symbol: symbol.to_owned(),
            account: of.map(in_words),
            flat: None,
        };
        let mut lock = self.0.borrow_mut();
        let day = lock.day.as_mut();
        let new = day.is_some_and(|day| day.kept.close_is_due(&at.key(), due));
        lock.changed |= new;
    }

    /// The broker shows nothing left to close in `symbol`.
    pub(crate) fn close_is_done(&self, at: RouteAsset<'_>, symbol: &str) {
        let mut lock = self.0.borrow_mut();
        let day = lock.day.as_mut();
        let new = day.is_some_and(|day| day.kept.close_is_done(&at.key(), symbol));
        lock.changed |= new;
    }

    /// Once a poll of the broker showing `symbol`: `flat_on` is the account it
    /// is on while nothing is open there. A close this run fired, on that
    /// account, is done once that lasted for `wait_ms`, whatever else the lock
    /// closed or followed since.
    pub(crate) fn confirm_close(
        &self,
        at: RouteAsset<'_>,
        symbol: &str,
        flat_on: Option<&AccountFacts>,
        now_ms: i64,
        wait_ms: i64,
    ) {
        let mut lock = self.0.borrow_mut();
        let key = at.key();
        if !lock.due.contains_key(&key) {
            return;
        }
        // The saved words name no mode: the account the lock fired on does.
        let sent = lock.sent.get(&key).and_then(Option::as_ref);
        let fired_on = sent.or_else(|| lock.due_accounts.get(&key));
        let other = |here: &AccountFacts| {
            let of = fired_on.and_then(|due| due.of.as_ref());
            of.is_some_and(|of| !of.same_account(here))
        };
        let flat_on = flat_on.filter(|here| !other(here));
        let day = lock.day.as_mut();
        let Some(due) = day.and_then(|day| day.kept.close_due(&key, symbol)) else {
            return;
        };
        let here = flat_on.map(in_words);
        let waited = flat_for(due.flat, now_ms);
        due.flat = (here.is_some() && here == due.account).then_some((waited, now_ms));
        let done = due.flat.is_some() && waited >= wait_ms;
        drop(lock);
        if done {
            self.close_is_done(at, symbol);
        }
    }

    /// The contract `at`'s one close was for, if that is not `symbol` and nobody
    /// was told so on it yet, on the account the lock fired on; and whether that
    /// close is still due. Asked to say it.
    pub(crate) fn left_open(
        &self,
        at: RouteAsset<'_>,
        here: &AccountFacts,
        symbol: &str,
    ) -> Option<(String, bool)> {
        let mut lock = self.0.borrow_mut();
        let due = lock.sent.get_mut(&at.key())?.as_mut()?;
        let fired_on = due.symbol.clone().filter(|fired_on| fired_on != symbol)?;
        let same = due.of.as_ref().is_some_and(|of| of.same_account(here));
        let on = (Some(AccountKey::of(here)), symbol.to_owned());
        if !same || !due.said_on.insert(on) {
            return None;
        }
        let day = lock.day.as_mut();
        let due = day.and_then(|day| day.kept.close_due(&at.key(), &fired_on));
        let still_due = due.is_some();
        Some((fired_on, still_due))
    }

    /// How many closes the day keeps as due, this run's own included.
    #[cfg(test)]
    pub(crate) fn closes_kept(&self) -> usize {
        let lock = self.0.borrow();
        (lock.kept_day()).map_or(0, |day| day.closes_due().count())
    }
}

fn in_words(of: &AccountFacts) -> String {
    format!("{} at {}", of.login, of.server)
}

/// How long it has been flat at `now_ms`, `flat` being that and the time told
/// before. Time in which nothing was read starts the count again.
pub(crate) fn flat_for(flat: Option<(i64, i64)>, now_ms: i64) -> i64 {
    let steady = |(_, told): &(i64, i64)| now_ms.saturating_sub(*told) <= LONGEST_STEP_MS;
    let (waited, told) = flat.filter(steady).unwrap_or((0, now_ms));
    waited + now_ms.saturating_sub(told).max(0)
}

impl TradingLock {
    /// Whether the lock can still close a position on `at` by itself today:
    /// refuse mode, with the daily limit and its auto-flatten on, and its one
    /// close not used up.
    #[must_use]
    pub fn closes<'a>(&self, at: impl Into<RouteAsset<'a>>) -> bool {
        let at = at.into();
        let key = at.key();
        let waits = self.due.contains_key(&key) && !self.sent.contains_key(&key);
        (self.day.as_ref()).is_some_and(|day| {
            let rules = day.rules.for_asset(at.asset);
            let fired = (day.kept.ledger(at)).is_some_and(|ledger| ledger.flattened.is_some());
            rules.mode == LockMode::Refuse
                && rules.daily_loss.enabled
                && rules.auto_flatten.enabled
                && (waits || !fired)
        })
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
                .map_or(" on an account not known then".to_owned(), |account| {
                    format!(" on account {account}")
                });
            format!(
                "{route}: the trading lock's close of {}{of} was not confirmed before Quantick was closed. Quantick will not send it. The position may still be open: check it in the terminal and close it by hand if it is",
                due.symbol
            )
        })
    }
}
