//! The account's half of the trading lock's auto-flatten
//! (`crate::trading_lock::TradingLock::check_flatten`).
//!
//! Contract: on every print and every broker poll, once the venue's events
//! are handled, the account tells the lock its open result and asks whether
//! its route's day passed the limit by the overshoot. The lock fires once
//! per route and date. While the route is due, an account holding a
//! position or orders there cancels its in-flight entries and calls its own
//! [`PaperAccount::flatten`], which asks no hand anything, once
//! for that firing, never again while it is in flight or after: a flatten
//! the venue refused is said, not resent. A broker route's flatten is
//! claimed at the lock, since its one venue moves between tabs; a
//! simulator's is marked on its own account. A broker shown with no link or
//! reconnecting gets it once it can take a write and sent a state, since
//! nothing reached it; refused because another account is logged in or none
//! could be read, it is due again (`other_account.rs`) until that account
//! shows nothing open and nothing working for [`RESULT_WAIT_MS`]: a terminal
//! that just logged in may list nothing yet. It goes only to the
//! account and the contract it fired on: another, or any if none was known,
//! gets nothing, and that is said. It fires once per asset, so a second
//! contract of it is the trader's to close.
//! Warn mode only says so. Nothing but prints and polls reaches it; no
//! control-plane call can fire it.

use quantick_trading::{
    AccountFacts, BrokerVenue, LinkState, OrderId, RejectReason, VenueEvent, VenueNotice,
    VenueRequest,
};

use super::PaperAccount;
use super::other_account::NOT_AFTER_A_RESTART;
use crate::route::{AccountKey, Route};
pub(super) use crate::trading_lock::LONGEST_STEP_MS;
use crate::trading_lock::{DueAccount, FollowedClose, LockHandle, RouteAsset};

/// What the lock's notice adds on a broker route.
const IF_REFUSED: &str = " - if the broker refuses it, close the position by hand";

/// The same while orders rest and what they protect may only not be listed.
const UNSEEN: &str = " - orders rest, but whether a position is open beside them is not known: none of them is cancelled until it is; check the terminal and cancel there by hand what is not needed";

/// What a refused close adds while the position is shown open.
const NOT_RESENT: &str =
    " - this close is not sent again: if the position is still open, close it by hand";

/// How long the lock's close may stay without a result before the trader is
/// told: longer than a silent link takes to be declared lost.
pub(super) const RESULT_WAIT_MS: i64 = 10_000;

/// The trading lock's close did not go through, or an exit was not sent: what
/// the window keeps in front of the trader until it is dismissed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockCloseNotice {
    pub title: String,
    pub message: String,
    /// It only brings a notice up to date: nothing to show if the trader
    /// dismissed that one.
    pub update: bool,
}

impl PaperAccount {
    /// Keep what `event` says about the lock's close on `route`. It decides
    /// nothing: a refusal does not name its close, so
    /// [`Self::check_lock_close`] judges by the position.
    pub(super) fn note_lock_close(&mut self, event: &VenueEvent, route: Route) {
        if let VenueEvent::Notice(notice) = event
            && self.note_unsent_exit(notice, route)
        {
            return;
        }
        let why = match event {
            VenueEvent::Rejected(
                reason @ (RejectReason::Venue {
                    request: Some(VenueRequest::Close),
                    ..
                }
                | RejectReason::Unclear {
                    request: VenueRequest::Close,
                    ..
                }
                | RejectReason::KillCloses),
            ) => reason.to_string(),
            VenueEvent::Notice(
                notice @ (VenueNotice::OutcomeUnknown {
                    request: VenueRequest::Close,
                    ..
                }
                | VenueNotice::NotSent {
                    request: VenueRequest::Close,
                }
                | VenueNotice::OtherAccount {
                    request: VenueRequest::Close,
                    ..
                }
                | VenueNotice::ExitDropped
                | VenueNotice::ExitCut { .. }),
            ) => notice.to_string(),
            VenueEvent::Notice(VenueNotice::AccountChanged) => return self.leave_lock_close(),
            VenueEvent::Notice(VenueNotice::LinkLost) => {
                self.unread(true);
                return;
            }
            _ => return,
        };
        self.explain_lock_close(why, route);
    }

    /// The one broker venue is on another account, whose position says nothing
    /// about this close: said once, and no longer followed.
    fn leave_lock_close(&mut self) {
        let asset = self.lock_at().asset.to_owned();
        for route in [Route::Demo, Route::Real] {
            let Some((lock, close)) = self.followed_close(route) else {
                continue;
            };
            lock.follow_close(route, None);
            let symbol = close.symbol;
            let at = RouteAsset {
                route,
                asset: &asset,
            };
            let ours = |due: &DueAccount| due.symbol.as_ref() == Some(&symbol);
            let due = lock.due_account(at).filter(ours);
            let still = if due.as_ref().is_some_and(|due| due.of.is_some()) {
                format!(
                    " It still goes out once if the first account is back today on a chart of {symbol}."
                )
            } else {
                String::new()
            };
            if let Some(mut due) = due {
                due.told = true;
                lock.keep_due_account(at, due);
            }
            // Never sent: its wait for a result has not begun.
            let how = if !close.on_its_way && close.told_ms.is_none() {
                "not sent"
            } else {
                "no longer followed"
            };
            self.say_lock_close(
                format!("{}: close of {symbol} {how}", route.word()),
                format!(
                    "The lock's close of {symbol} is {how}: the broker account changed.{still} Check that account in the terminal."
                ),
                false,
            );
        }
    }

    /// The venue counts its states from its own start: a count of the one
    /// attached before says nothing.
    pub(super) fn recount_lock_close(&self) {
        for route in [Route::Demo, Route::Real] {
            if let Some((lock, mut close)) = self.followed_close(route) {
                close.quiet_at = None;
                lock.follow_close(route, Some(close));
            }
        }
    }

    fn explain_lock_close(&self, why: String, route: Route) {
        if let Some((lock, mut close)) = self.followed_close(route)
            && close.on_its_way
            && close.symbol == self.symbol
        {
            close.why = Some(why);
            lock.follow_close(route, Some(close));
        }
    }

    /// Once a poll, after the broker's waiting lines were read: how the lock's
    /// close stands, at the told `now_ms`. With no close in flight, a state
    /// read after that shows it done or failed; with no result for
    /// [`RESULT_WAIT_MS`] (twice that while only the state is missing),
    /// whatever symbol is watched, that is said. A terminal logged out reads
    /// as holding nothing, so it decides nothing; nor does a position that did
    /// not read. It only
    /// reads the venue and speaks; nothing here sends.
    pub(super) fn check_lock_close(&mut self, now_ms: i64) {
        let Some(broker) = self.broker() else {
            return;
        };
        let route =
            (broker.account()).map_or(self.route_kind(), |of| crate::route::of_mode(of.trade_mode));
        self.confirm_close(route, now_ms);
        let waits = self.drop_due(route, now_ms);
        let (Some((lock, mut close)), Some(broker)) = (self.followed_close(route), self.broker())
        else {
            return;
        };
        let quiet = close.symbol == self.symbol
            && broker.link_state() == LinkState::Up
            && broker.account().is_some()
            && !broker.position_unknown()
            && broker.closes_in_flight() == 0;
        let wait_ms = RESULT_WAIT_MS * if quiet { 2 } else { 1 };
        let (reads, open) = (broker.state_reads(), broker.position().is_some());
        // Listed as gone with no fill that closed it: not confirmed.
        let known = open || broker.position_proven();
        let read_since = quiet && known && close.quiet_at.is_some_and(|at| at != reads);
        close.quiet_at = if quiet {
            close.quiet_at.or(Some(reads))
        } else {
            None
        };
        let symbol = close.symbol.clone();
        if read_since && !open && (close.on_its_way || !waits) {
            lock.follow_close(route, None);
            let asset = self.lock_at().asset;
            lock.close_is_done(RouteAsset { route, asset }, &symbol);
            if close.said {
                self.say_lock_close(
                    format!("{}: {symbol} is closed", route.word()),
                    format!("The broker reports no open position in {symbol}."),
                    true,
                );
            }
            return;
        }
        if close.on_its_way {
            let step = close.told_ms.map_or(0, |told| now_ms.saturating_sub(told));
            close.waited_ms += step.clamp(0, LONGEST_STEP_MS);
            close.told_ms = Some(now_ms);
            let why = (close.why.as_deref()).unwrap_or("the broker gave no reason");
            if read_since {
                let then = if why == RejectReason::KillCloses.to_string() {
                    "If it stays open, check it in the terminal."
                } else {
                    "The lock does not try again: close it by hand in the terminal."
                };
                self.say_lock_close(
                    format!("{}: {symbol} is still open", route.word()),
                    format!(
                        "The trading lock tried to close {symbol} and it is still open: {why}. {then}"
                    ),
                    false,
                );
                (close.on_its_way, close.said) = (false, true);
            } else if !close.overdue && close.waited_ms >= wait_ms {
                self.say_lock_close(
                    format!("{}: close of {symbol} not confirmed", route.word()),
                    format!(
                        "The trading lock tried to close {symbol} and no result came yet. The position may still be open: check it in the terminal and close it by hand there if it is."
                    ),
                    false,
                );
                (close.overdue, close.said) = (true, true);
            }
        }
        lock.follow_close(route, Some(close));
    }

    /// Tell the lock's day whether the broker shows nothing open here.
    fn confirm_close(&self, route: Route, now_ms: i64) {
        let (Some(lock), Some(broker)) = (self.lock_on(route), self.broker()) else {
            return;
        };
        let flat = route.is_broker()
            && !self.unread(false)
            && broker.link_state() == LinkState::Up
            && broker.is_read()
            && broker.position().is_none()
            && broker.position_proven()
            && !broker.position_unknown()
            && broker.closes_in_flight() == 0;
        let asset = self.lock_at().asset;
        lock.confirm_close(
            RouteAsset { route, asset },
            &self.symbol,
            broker.account().filter(|_| flat),
            now_ms,
            RESULT_WAIT_MS,
        );
    }

    /// The lock's close on `route`, while it is followed.
    pub(super) fn followed_close(&self, route: Route) -> Option<(LockHandle, FollowedClose)> {
        let lock = self.lock_on(route).filter(|_| route.is_broker())?;
        let close = lock.followed_close(route)?;
        Some((lock.clone(), close))
    }

    /// The one notice slot: the newest replaces the one waiting, and an
    /// update of one the window has not taken yet is shown in its place.
    pub(super) fn say_lock_close(&mut self, title: String, message: String, update: bool) {
        let unseen = (self.outbox.lock_close.as_ref()).is_some_and(|waiting| !waiting.update);
        self.outbox.lock_close = Some(LockCloseNotice {
            title,
            message,
            update: update && !unseen,
        });
    }

    /// What the toast of a refusal adds: a close the broker refused or did not
    /// answer clearly, the lock's or the trader's, leaves the position to the trader.
    pub(super) fn refusal_leaves(&self, reason: &RejectReason) -> &'static str {
        let close = matches!(
            reason,
            RejectReason::Venue {
                request: Some(VenueRequest::Close),
                ..
            } | RejectReason::Unclear {
                request: VenueRequest::Close,
                ..
            }
        );
        if close && self.may_be_open() && !self.lock_waits(self.route_kind()) {
            NOT_RESENT
        } else {
            ""
        }
    }

    /// Whether a position is open, or listed and not read.
    fn may_be_open(&self) -> bool {
        self.venue().position().is_some() || self.venue().position_unknown()
    }

    /// Tell the lock this account's open result, and flatten once when its
    /// route's auto-flatten is due.
    pub(super) fn watch_lock(&mut self) {
        let route = self.route_kind();
        let Some(lock) = self.told_lock().cloned() else {
            return;
        };
        let asset = self.lock_at().asset.to_owned();
        let at = RouteAsset {
            route,
            asset: &asset,
        };
        let held = route.is_broker() && self.may_be_open();
        // Asked first: it is what notes that the link is down.
        let unread = route.is_broker() && self.unread(false);
        // Orders alone may hide a position: its stop is not to be cancelled
        // with nothing closed.
        let unseen = route.is_broker()
            && !held
            && !(self.broker()).is_some_and(|broker| broker.is_read() && broker.position_proven());
        let waits = unread || unseen || self.cannot_write();
        if let Some(sentence) = lock.check_flatten(at) {
            tracing::warn!(
                target: "quantick::trading_lock",
                schema_version = 1_u8,
                event_code = "TRADING_LOCK_AUTO_FLATTEN_FIRED",
                route = route.id(),
                "{sentence}"
            );
            if route.is_broker() && lock.flatten_due(at).is_some() {
                let due = DueAccount {
                    of: self.broker().and_then(BrokerVenue::account).cloned(),
                    symbol: (unseen || !self.is_flat()).then(|| self.symbol.clone()),
                    ..DueAccount::default()
                };
                if held || (unseen && (!self.is_flat() || due.of.is_some())) {
                    lock.close_is_due(at, &self.symbol, due.of.as_ref());
                }
                lock.keep_due_account(at, due);
            }
            let if_refused =
                if route.is_broker() && !self.is_flat() && lock.flatten_due(at).is_some() {
                    if unseen { UNSEEN } else { IF_REFUSED }
                } else {
                    ""
                };
            self.set_toast(format!("{}: {sentence}{if_refused}", route.word()));
            if held && lock.flatten_due(at).is_some() && waits {
                let symbol = self.symbol.clone();
                self.say_lock_close(
                    format!("{}: {symbol} is open, nothing was sent", route.word()),
                    format!(
                        "The trading lock fired on {symbol}, but the broker link is down or only just back: nothing was sent. The lock tries once when the link is back on a chart of {symbol}, and that may not work. Check the position in the terminal and close it by hand.{NOT_AFTER_A_RESTART}"
                    ),
                    false,
                );
                let waits = FollowedClose {
                    symbol,
                    said: true,
                    ..FollowedClose::default()
                };
                lock.follow_close(route, Some(waits));
            }
        }
        let Some(fired) = lock.flatten_due(at) else {
            return;
        };
        let told = (lock.due_account(at)).is_some_and(|due| due.told);
        let sent_for = (self.seat_on(route)).and_then(|seat| seat.flattened_for.get());
        if !self.due_here(&lock, at) || (!route.is_broker() && sent_for == Some(fired)) || waits {
            return;
        }
        if self.is_flat() || (route.is_broker() && !lock.claim_flatten(at)) {
            return;
        }
        if let Some(seat) = self.seat_on(route) {
            seat.flattened_for.set(Some(fired));
        }
        if held {
            let of = self.broker().and_then(BrokerVenue::account);
            lock.close_is_due(at, &self.symbol, of);
            let symbol = self.symbol.clone();
            let waited = (lock.followed_close(route)).filter(|waits| waits.symbol == symbol);
            let said = told || waited.as_ref().is_some_and(|waits| waits.said);
            if said {
                self.say_lock_close(
                    format!("{}: the lock tried to close {symbol}", route.word()),
                    format!(
                        "The broker is back and the trading lock tried to close {symbol}. The position is open until that close fills: check it in the terminal."
                    ),
                    true,
                );
            }
            let sent = FollowedClose {
                symbol,
                on_its_way: true,
                said,
                uncancelled: waited.map_or_else(Vec::new, |waits| waits.uncancelled),
                ..FollowedClose::default()
            };
            lock.follow_close(route, Some(sent));
        } else if route.is_broker() {
            // Only orders are left to cancel.
            lock.close_is_done(at, &self.symbol);
        }
        // The venue's flatten cancels what is working; an entry still in
        // flight is cancelled first so it cannot open after the close.
        let mut entries: Vec<OrderId> = Vec::new();
        self.venue().in_flight_entries(&mut entries);
        for id in entries {
            self.cancel_order(id);
        }
        // Refused before it left: no answer from the broker will follow.
        let blocked = (self.flatten().into_iter()).find_map(|event| match event {
            VenueEvent::Rejected(reason) => Some(reason.to_string()),
            _ => None,
        });
        if let Some(why) = blocked {
            self.explain_lock_close(why, route);
        }
        tracing::warn!(
            target: "quantick::trading_lock",
            schema_version = 1_u8,
            event_code = "TRADING_LOCK_AUTO_FLATTEN_SENT",
            route = route.id(),
            "the trading lock sent its flatten; the close is journaled when it fills"
        );
    }

    /// Whether the due flatten of `at` may go to the account and the contract on
    /// screen: those it fired on. Elsewhere, that nothing is sent is said once.
    fn due_here(&mut self, lock: &LockHandle, at: RouteAsset<'_>) -> bool {
        let Some(mut due) = lock.due_account(at) else {
            return true;
        };
        let here = self.broker().and_then(BrokerVenue::account);
        let symbol = &self.symbol;
        let fired_on = due.symbol.as_ref().unwrap_or(symbol);
        let same = |of: &AccountFacts| here.is_some_and(|here| of.same_account(here));
        let mut title = format!("{}: the lock sent no close for {fired_on}", at.route.word());
        let message = match (&due.of, &due.symbol) {
            (Some(of), Some(fired_on)) if same(of) => {
                if fired_on == symbol {
                    return true;
                }
                title = format!(
                    "{}: {fired_on} may still have to be closed",
                    at.route.word()
                );
                format!(
                    "The trading lock fired on {fired_on} and its close was not sent. This chart shows {symbol}, so nothing is sent or cancelled here. The close goes out once if {fired_on} is back on the chart of this account today, and that may not work. {fired_on} may still be open: check it in the terminal and close it by hand. What is open or working in {symbol} is left to you.{NOT_AFTER_A_RESTART}"
                )
            }
            (Some(_), _) if here.is_none() || self.is_flat() => return false,
            (Some(of), None) if same(of) => format!(
                "The trading lock fired while nothing was open or working on its chart, so it closes nothing later. What is open or working in {symbol} now is left to you: close it by hand or press Flatten."
            ),
            (Some(of), None) => format!(
                "The trading lock fired on account {} at {} while nothing was open or working on its chart. Another account is logged in. The lock closes nothing on either today: close by hand, or press Flatten, what has to be closed.",
                of.login, of.server
            ),
            (Some(of), Some(_)) => format!(
                "The trading lock fired on {fired_on} on account {} at {}. Another account is logged in, so nothing was sent. The lock closes nothing on this one today. A close still due there goes out once if that account is back today on a chart of {fired_on}. Check both in the terminal and close by hand, or press Flatten, what has to be closed.",
                of.login, of.server
            ),
            (None, _) => format!(
                "The trading lock fired on {fired_on}, but the account was not known: nothing was sent and nothing will be. If a position is open, close it by hand or press Flatten."
            ),
        };
        if (due.said_on).insert((here.map(AccountKey::of), symbol.clone())) {
            due.told = true;
            lock.keep_due_account(at, due);
            self.say_lock_close(title, message, false);
        }
        false
    }

    /// The lock's one close was for another contract of the asset: that it closes
    /// nothing in this one is said once, if something is open or working here.
    /// Asked last in a poll: a notice that waits is not replaced by this one.
    pub(super) fn say_left_open(&mut self) {
        let shown = self.may_be_open() || !self.venue().working_orders().is_empty();
        if !shown || self.outbox.lock_close.is_some() {
            return;
        }
        let at = self.lock_at();
        let symbol = &self.symbol;
        let here = self.broker().and_then(BrokerVenue::account);
        let Some(lock) = self.lock_on(at.route) else {
            return;
        };
        let Some((fired_on, due)) = here.and_then(|here| lock.left_open(at, here, symbol)) else {
            return;
        };
        // This popup covers the one that said how that close stands.
        let there = if due {
            format!(" {fired_on} may still be open too: check it in the terminal.")
        } else {
            String::new()
        };
        let title = format!("{}: the lock closes nothing in {symbol}", at.route.word());
        let message = format!(
            "The trading lock fired on {fired_on} and closes no other contract today. What is open or working in {symbol} is left to you: close it by hand or press Flatten.{there}"
        );
        self.say_lock_close(title, message, false);
    }

    /// Whether what the broker shows is from before its link was last down;
    /// `lost` says that it just was.
    pub(super) fn unread(&self, lost: bool) -> bool {
        let (Some(lock), Some(broker)) = (self.host_lock(), self.broker()) else {
            return false;
        };
        let down = lost || broker.link_state() == LinkState::Lost;
        lock.unread(broker.state_reads(), down)
    }

    /// Whether the broker shown would refuse any write now: reconnecting, its
    /// link not up, or its account not read, or not again since it was away.
    pub(super) fn cannot_write(&self) -> bool {
        let up =
            |broker: &dyn BrokerVenue| broker.link_state() == LinkState::Up && broker.is_read();
        self.broker_shown()
            && (self.entry_block() == Some(super::venues::RECONNECTING_BLOCK)
                || !self.broker().is_some_and(up))
    }
}
