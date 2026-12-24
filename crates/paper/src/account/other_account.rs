//! An exit that was not sent because another account is logged in. The trader
//! believes the position closed or protected, and the toast of the account
//! change follows at once: it goes to the popup the lock's close uses.

use quantick_trading::{VenueNotice, VenueRequest};

use super::{LockCloseNotice, PaperAccount};
use crate::route::Route;
use crate::trading_lock::{FollowedClose, RouteAsset};

/// The title of the popup of an exit not sent: what the lock says while it is
/// up is added to it.
pub const EXIT_NOT_SENT: &str = "NOT sent to the broker";

impl PaperAccount {
    /// Keep what `notice` says of an exit not sent; an entry stays a toast.
    /// `true` for the lock's own close: the lock says it and tries again.
    pub(super) fn note_unsent_exit(&mut self, notice: &VenueNotice, route: Route) -> bool {
        let closes = match notice {
            VenueNotice::OtherAccount {
                request,
                exit: true,
                ..
            } => *request == VenueRequest::Close,
            VenueNotice::CancelNotSent { .. } => true,
            _ => return false,
        };
        if closes && self.lock_tries_again(notice, route) {
            return true;
        }
        let said = format!("{notice}.");
        let exits = &mut self.outbox.unsent_exits;
        if !exits.contains(&said) {
            exits.push(said);
        }
        false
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
        let Some((lock, close)) = (self.followed_close(route))
            .filter(|(_, close)| close.on_its_way && close.symbol == self.symbol)
        else {
            return false;
        };
        let asset = self.lock_at().asset.to_owned();
        let at = RouteAsset {
            route,
            asset: &asset,
        };
        if close.why.is_some() || self.closes_in_flight() > 0 || !lock.unclaim_flatten(at) {
            return close.said;
        }
        // Only a state read from here on says what is open, and where.
        self.unread(true);
        let symbol = close.symbol;
        self.say_lock_close(
            format!("{}: the lock's close of {symbol} was not sent", route.word()),
            format!(
                "{notice}. The trading lock tries to close {symbol} again when that account is read. Until then the position may be open: check it in the terminal."
            ),
            close.said,
        );
        let waits = FollowedClose {
            symbol,
            said: true,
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
        if said.is_empty() {
            return close;
        }
        said.push(
            "Nothing of this, nor what waited for it, is sent again. A part of the exit may have gone out, and a stop order may already be cancelled: check the position's protection now, and what is open on that account, and press again."
                .to_owned(),
        );
        said.extend(close.map(|close| close.message));
        Some(LockCloseNotice {
            title: EXIT_NOT_SENT.to_owned(),
            message: said.join("\n"),
            update: false,
        })
    }
}
