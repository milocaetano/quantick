//! An exit that was not sent because another account is logged in. The trader
//! believes the position closed or protected, and the toast of the account
//! change follows at once: it goes to the popup the lock's close uses.

use quantick_trading::{VenueNotice, VenueRequest};

use super::{LockCloseNotice, PaperAccount};
use crate::route::Route;
use crate::trading_lock::{DueAccount, FollowedClose, LockHandle, RouteAsset};

/// The title of the popup of an exit not sent: what the lock says while it is
/// up is added to it.
pub const EXIT_NOT_SENT: &str = "NOT sent to the broker";

/// What waits to be closed is known to this run alone.
pub(super) const NOT_AFTER_A_RESTART: &str = " If Quantick is closed, this is not tried again.";

impl PaperAccount {
    /// Keep what `notice` says of an exit not sent; an entry stays a toast.
    /// `true` while the lock has its close back: it says so and tries again. A
    /// cancel not sent is said whatever becomes of the close, once per order.
    pub(super) fn note_unsent_exit(&mut self, notice: &VenueNotice, route: Route) -> bool {
        let (closes, cancel) = match notice {
            VenueNotice::OtherAccount {
                request,
                exit: true,
                ..
            } => (*request == VenueRequest::Close, false),
            VenueNotice::CancelNotSent { .. } => (true, true),
            _ => return false,
        };
        let tries_again = closes && self.lock_tries_again(notice, route);
        let said = format!("{notice}.");
        if cancel && let Some((lock, mut close)) = self.followed_here(route) {
            if !close.uncancelled.contains(&said) {
                close.uncancelled.push(said.clone());
                lock.follow_close(route, Some(close));
                self.outbox.unsent_cancels.push(said);
            }
            return tries_again;
        }
        let exits = &mut self.outbox.unsent_exits;
        if !tries_again && !exits.contains(&said) {
            exits.push(said);
        }
        tries_again
    }

    fn followed_here(&self, route: Route) -> Option<(LockHandle, FollowedClose)> {
        (self.followed_close(route)).filter(|(_, close)| close.symbol == self.symbol)
    }

    /// The account the lock fired on has nothing open and nothing working any
    /// more: its close is not due, so that a later position is not taken for it.
    pub(super) fn drop_due(&mut self, lock: &LockHandle, at: RouteAsset<'_>) {
        let here = |due: &DueAccount| due.symbol.as_ref() == Some(&self.symbol);
        let Some(due) = lock.due_account(at).filter(here) else {
            return;
        };
        lock.claim_flatten(at);
        if due.told && lock.followed_close(at.route).is_none() {
            let symbol = self.symbol.clone();
            self.say_lock_close(
                format!("{}: {symbol} is closed", at.route.word()),
                format!("The broker reports nothing open in {symbol}: the lock has nothing left to close."),
                true,
            );
        }
    }

    /// Whether the lock still has to close what is open here.
    pub(super) fn lock_waits(&self, route: Route) -> bool {
        let asset = self.lock_at().asset;
        (self.followed_close(route)).is_some_and(|(lock, close)| {
            let due = lock.due_account(RouteAsset { route, asset });
            close.symbol == self.symbol && !close.on_its_way && due.is_some()
        })
    }

    /// Give the lock its close back: nothing of it was sent. Not while one of
    /// it may still be on its way, or was answered otherwise. The popup opens
    /// for the first time alone.
    fn lock_tries_again(&mut self, notice: &VenueNotice, route: Route) -> bool {
        if self.lock_waits(route) {
            return true;
        }
        let Some((lock, close)) = (self.followed_here(route)).filter(|(_, close)| close.on_its_way)
        else {
            return false;
        };
        let asset = self.lock_at().asset.to_owned();
        let at = RouteAsset {
            route,
            asset: &asset,
        };
        if close.why.is_some() || self.closes_in_flight() > 0 || !lock.unclaim_flatten(at) {
            return false;
        }
        // Only a state read from here on says what is open, and where.
        self.unread(true);
        let symbol = close.symbol;
        // A cancel is said beside this.
        let why = match notice {
            VenueNotice::CancelNotSent { .. } => String::new(),
            _ => format!("{notice}. "),
        };
        self.say_lock_close(
            format!("{}: the lock's close of {symbol} was not sent", route.word()),
            format!(
                "{why}The trading lock tries to close {symbol} again when that account is read. Until then the position may be open: check it in the terminal.{NOT_AFTER_A_RESTART}"
            ),
            close.said,
        );
        let waits = FollowedClose {
            symbol,
            said: true,
            uncancelled: close.uncancelled,
            ..FollowedClose::default()
        };
        lock.follow_close(route, Some(waits));
        true
    }

    /// What the popup has to show, once: the exits not sent and the lock's close
    /// that did not go through, in one, as a later popup covers the one shown.
    pub fn take_lock_close(&mut self) -> Option<LockCloseNotice> {
        let close = self.outbox.lock_close.take();
        let mut said = std::mem::take(&mut self.outbox.unsent_exits);
        let cancels = std::mem::take(&mut self.outbox.unsent_cancels);
        if said.is_empty() && cancels.is_empty() {
            return close;
        }
        if !said.is_empty() {
            said.push(
                "Nothing of this, nor what waited for it, is sent again. A part of the exit may have gone out, and a stop order may already be cancelled: check the position's protection now, and what is open on that account, and press again."
                    .to_owned(),
            );
        }
        if !cancels.is_empty() {
            said.extend(cancels);
            said.push(
                "Check the order in the terminal, and cancel it there if it still rests."
                    .to_owned(),
            );
        }
        said.extend(close.map(|close| close.message));
        Some(LockCloseNotice {
            title: EXIT_NOT_SENT.to_owned(),
            message: said.join("\n"),
            update: false,
        })
    }
}
