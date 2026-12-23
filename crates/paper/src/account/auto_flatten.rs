//! The account's half of the trading lock's auto-flatten
//! (`crate::trading_lock::TradingLock::check_flatten`).
//!
//! Contract: on every print and every broker poll, once the venue's events
//! are handled, the account tells the lock its open result and asks whether
//! its route's day passed the limit by the overshoot. The lock fires once
//! per route and date. While the route is due, an account holding a
//! position or orders there cancels its in-flight entries and calls its own
//! [`PaperAccount::flatten`] — the path every flatten button takes — once
//! for that firing, never again while it is in flight or after: a flatten
//! the venue refused is said, not resent. A broker route's flatten is
//! claimed at the lock, since its one venue moves between tabs; a
//! simulator's is marked on its own account. While a broker shown can take
//! no close ([`PaperAccount::close_block`]) nothing is claimed and nothing
//! sent, and the trader is told; once it can, it gets the one flatten.
//! Warn mode only says so. Nothing but prints and polls reaches it; no
//! control-plane call can fire it.

use quantick_trading::{
    BrokerVenue, LinkState, OrderId, RejectReason, VenueEvent, VenueNotice, VenueRequest,
};

use super::PaperAccount;
use crate::route::Route;
use crate::trading_lock::{FollowedClose, LockHandle, RouteAsset};

/// What the lock's notice adds on a broker route.
const SENT_ONCE: &str = " - the broker is asked once: if it refuses, close the position by hand";

/// What a refused close adds while the position is shown open.
const NOT_RESENT: &str =
    " - this close is not sent again: if the position is still open, close it by hand";

/// How long the lock's close may stay without a result before the trader is
/// told: longer than a silent link takes to be declared lost.
pub(super) const RESULT_WAIT_MS: i64 = 10_000;

/// How long a venue may take no close over a link that is up before the
/// trader is told: a link just back reads its first state within that.
pub(super) const BLOCK_WAIT_MS: i64 = 3_000;

/// The trading lock's close did not go through: what the window keeps in
/// front of the trader until it is dismissed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockCloseNotice {
    pub title: String,
    pub message: String,
    /// It only brings a notice up to date: nothing to show if the trader
    /// dismissed that one.
    pub update: bool,
}

/// What a broker's last readable state showed.
#[derive(Debug, Clone)]
pub(super) struct LastRead {
    symbol: String,
    route: Route,
    open: bool,
}

impl PaperAccount {
    /// Keep what `event` says about the lock's close on `route`. It decides
    /// nothing: a refusal does not name its close, so
    /// [`Self::check_lock_close`] judges by the position.
    pub(super) fn note_lock_close(&mut self, event: &VenueEvent, route: Route) {
        let why = match event {
            VenueEvent::Rejected(
                reason @ RejectReason::Venue {
                    request: Some(VenueRequest::Close),
                    ..
                },
            ) => reason.to_string(),
            VenueEvent::Notice(notice @ VenueNotice::OutcomeUnknown { id: None }) => {
                notice.to_string()
            }
            VenueEvent::Notice(VenueNotice::AccountChanged) => return self.leave_lock_close(),
            _ => return,
        };
        self.explain_lock_close(why, route);
    }

    /// The one broker venue is on another account, whose position says nothing
    /// about this close: said once, and no longer followed.
    fn leave_lock_close(&mut self) {
        for route in [Route::Demo, Route::Real] {
            let Some((lock, close)) = self.followed_close(route) else {
                continue;
            };
            lock.follow_close(route, None);
            let symbol = close.symbol;
            self.say_lock_close(
                format!("{}: close of {symbol} no longer followed", route.word()),
                format!(
                    "The lock's close of {symbol} is no longer followed: the broker account changed. Check that account in the terminal."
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
    /// as holding nothing, so it decides nothing. It only
    /// reads the venue and speaks; nothing here sends.
    pub(super) fn check_lock_close(&mut self, now_ms: i64) {
        let Some(broker) = self.broker() else {
            return;
        };
        let route =
            (broker.account()).map_or(self.route_kind(), |of| Route::of_mode(of.trade_mode));
        let Some((lock, mut close)) = self.followed_close(route) else {
            return;
        };
        let quiet = close.symbol == self.symbol
            && broker.link_state() == LinkState::Up
            && broker.account().is_some()
            && broker.closes_in_flight() == 0;
        let wait_ms = RESULT_WAIT_MS * if quiet { 2 } else { 1 };
        let (reads, open) = (broker.state_reads(), broker.position().is_some());
        let read_since = quiet && close.quiet_at.is_some_and(|at| at != reads);
        close.quiet_at = if quiet {
            close.quiet_at.or(Some(reads))
        } else {
            None
        };
        let symbol = close.symbol.clone();
        if read_since && !open {
            lock.follow_close(route, None);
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
            close.wait(now_ms);
            let why = (close.why.as_deref()).unwrap_or("the broker gave no reason");
            if read_since {
                self.say_lock_close(
                    format!("{}: {symbol} is still open", route.word()),
                    format!(
                        "The trading lock tried to close {symbol} and it is still open: {why}. The lock does not try again: close it by hand in the terminal."
                    ),
                    false,
                );
                (close.on_its_way, close.said) = (false, true);
            } else if !close.overdue && close.waited_ms >= wait_ms {
                self.say_lock_close(
                    format!("{}: close of {symbol} not confirmed", route.word()),
                    format!(
                        "The trading lock sent its close of {symbol} and no result came yet. The position may still be open: check it in the terminal and close it by hand there if it is."
                    ),
                    false,
                );
                (close.overdue, close.said) = (true, true);
            }
        }
        lock.follow_close(route, Some(close));
    }

    /// Once a poll, after [`Self::watch_lock`]: the lock is due and the venue
    /// takes no close, so nothing was claimed or sent. Said once, with the
    /// venue's reason: at once for a link that is down or a chart that left
    /// the symbol meanwhile, else after [`BLOCK_WAIT_MS`]. A terminal logged
    /// out shows no position: it is said too, unless the last state that
    /// could be read was flat.
    pub(super) fn warn_unsent(&mut self, now_ms: i64) {
        self.warn_left_unsent();
        let (Some(block), Some(lock)) = (self.close_block(), self.trading_lock().cloned()) else {
            return;
        };
        let logged_out = self
            .broker()
            .is_some_and(|broker| broker.account().is_none());
        let mut route = self.route_kind();
        let mut open = self.position_summary().is_some();
        if logged_out {
            open = true;
            // With no account, the route is the one last read.
            if let Some(read) = (self.last_read.as_ref()).filter(|of| of.symbol == self.symbol) {
                (route, open) = (read.route, read.open);
            }
        }
        let asset = self.lock_at().asset.to_owned();
        let at = RouteAsset {
            route,
            asset: &asset,
        };
        if !route.is_broker() || !open || !lock.flatten_unclaimed(at) {
            return;
        }
        let mut waits = (lock.followed_close(route))
            .filter(|close| close.symbol == self.symbol && !close.on_its_way)
            .unwrap_or_else(|| FollowedClose {
                symbol: self.symbol.clone(),
                ..FollowedClose::default()
            });
        if waits.said {
            return;
        }
        let why = if logged_out {
            "the terminal is logged out, so Quantick cannot see the position"
        } else {
            block
        };
        waits.why = Some(why.to_owned());
        waits.wait(now_ms);
        let down = self.broker().map(BrokerVenue::link_state) != Some(LinkState::Up);
        if down || waits.waited_ms >= BLOCK_WAIT_MS {
            self.say_unsent(&mut waits, route);
        }
        lock.follow_close(route, Some(waits));
    }

    /// The chart went to another symbol while the lock's close waited and
    /// nothing was said yet: no later check sees that position.
    fn warn_left_unsent(&mut self) {
        for route in [Route::Demo, Route::Real] {
            if self.broker().is_some()
                && let Some((lock, mut waits)) = self.followed_close(route)
                && !waits.on_its_way
                && !waits.said
                && waits.symbol != self.symbol
            {
                self.say_unsent(&mut waits, route);
                lock.follow_close(route, Some(waits));
            }
        }
    }

    fn say_unsent(&mut self, waits: &mut FollowedClose, route: Route) {
        waits.said = true;
        let symbol = &waits.symbol;
        let why = (waits.why.as_deref()).unwrap_or("the broker takes no orders");
        self.say_lock_close(
            format!("{}: nothing was sent to close {symbol}", route.word()),
            format!(
                "The trading lock fired on {symbol}, but nothing was sent: {why}. The position may still be open. The lock closes it once, today, only when the broker takes orders again and {symbol} is on screen with this broker account selected. Contracts added to it by hand are closed with it; a position opened only in the terminal is not touched. Close by hand in the terminal if you cannot wait."
            ),
            false,
        );
    }

    /// Keep what the broker shows now, while it can say: a terminal that logs
    /// out next takes the position and the account's kind with it.
    fn note_last_read(&mut self) {
        let Some(broker) = self.broker() else {
            return;
        };
        let open = broker.position().is_some();
        if let Some(facts) = broker.account()
            && (open || broker.write_block().is_none())
        {
            self.last_read = Some(LastRead {
                symbol: self.symbol.clone(),
                route: Route::of_mode(facts.trade_mode),
                open,
            });
        }
    }

    /// The lock's close on `route`, while it is followed.
    fn followed_close(&self, route: Route) -> Option<(LockHandle, FollowedClose)> {
        let lock = self.trading_lock().filter(|_| route.is_broker())?;
        let close = lock.followed_close(route)?;
        Some((lock.clone(), close))
    }

    /// The one notice slot: the newest replaces the one waiting, and an
    /// update of one the window has not taken yet is shown in its place.
    fn say_lock_close(&mut self, title: String, message: String, update: bool) {
        let unseen = (self.outbox.lock_close.as_ref()).is_some_and(|waiting| !waiting.update);
        self.outbox.lock_close = Some(LockCloseNotice {
            title,
            message,
            update: update && !unseen,
        });
    }

    /// What the toast of a refusal adds: a close the broker refused, the
    /// lock's or the trader's, leaves the position to the trader.
    pub(super) fn refusal_leaves(&self, reason: &RejectReason) -> &'static str {
        let close = matches!(
            reason,
            RejectReason::Venue {
                request: Some(VenueRequest::Close),
                ..
            }
        );
        if close && self.position_summary().is_some() {
            NOT_RESENT
        } else {
            ""
        }
    }

    /// Tell the lock this account's open result, and flatten once when its
    /// route's auto-flatten is due.
    pub(super) fn watch_lock(&mut self) {
        self.note_last_read();
        let route = self.route_kind();
        let Some(lock) = self.told_lock().cloned() else {
            return;
        };
        let asset = self.lock_at().asset.to_owned();
        let at = RouteAsset {
            route,
            asset: &asset,
        };
        let held = route.is_broker() && self.position_summary().is_some();
        if let Some(sentence) = lock.check_flatten(at) {
            tracing::warn!(
                target: "quantick::trading_lock",
                schema_version = 1_u8,
                event_code = "TRADING_LOCK_AUTO_FLATTEN_FIRED",
                route = route.id(),
                "{sentence}"
            );
            let sent_once =
                if route.is_broker() && !self.is_flat() && lock.flatten_due(at).is_some() {
                    SENT_ONCE
                } else {
                    ""
                };
            self.set_toast(format!("{}: {sentence}{sent_once}", route.word()));
        }
        let Some(fired) = lock.flatten_due(at) else {
            return;
        };
        if self.flattened_for == Some(fired) || self.is_flat() || self.close_block().is_some() {
            return;
        }
        if route.is_broker() && !lock.claim_flatten(at) {
            return;
        }
        self.flattened_for = Some(fired);
        if held {
            let symbol = self.symbol.clone();
            let said = (lock.followed_close(route))
                .is_some_and(|waits| waits.said && waits.symbol == symbol);
            if said {
                self.say_lock_close(
                    format!("{}: the lock sent its close of {symbol}", route.word()),
                    format!(
                        "The broker takes orders again and the trading lock sent its close of {symbol}. The position is open until it fills: check it in the terminal."
                    ),
                    true,
                );
            }
            let sent = FollowedClose {
                symbol,
                on_its_way: true,
                said,
                ..FollowedClose::default()
            };
            lock.follow_close(route, Some(sent));
        }
        // The venue's flatten cancels what is working; an entry still in
        // flight is cancelled first so it cannot open after the close.
        let mut entries: Vec<OrderId> = Vec::new();
        self.venue().in_flight_entries(&mut entries);
        for id in entries {
            let events = self.venue_mut().cancel(id);
            self.handle_events(events);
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

    /// Why the broker shown would not take a close now, if it would not: the
    /// one answer for claiming the lock's flatten and for saying that it
    /// waits. A flatten sent into it would spend the claim on a refusal.
    fn close_block(&self) -> Option<&'static str> {
        if !self.broker_shown() {
            return None;
        }
        let reconnecting = super::venues::RECONNECTING_BLOCK;
        (self.entry_block())
            .filter(|block| *block == reconnecting)
            .or_else(|| self.broker().and_then(BrokerVenue::write_block))
    }

    /// Whether the broker shown cannot say what is open: reconnecting, or
    /// its link not up.
    pub(super) fn cannot_write(&self) -> bool {
        self.broker_shown()
            && (self.entry_block() == Some(super::venues::RECONNECTING_BLOCK)
                || self.broker().map(BrokerVenue::link_state) != Some(LinkState::Up))
    }
}
