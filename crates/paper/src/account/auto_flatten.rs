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
//! simulator's is marked on its own account. A broker shown with no link or
//! reconnecting gets it once it can take a write, since nothing reached it.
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

impl PaperAccount {
    /// Follow the close the lock sent through `event`: filled, it is done;
    /// refused, or left without an answer or a link, it raises
    /// [`LockCloseNotice`], once for each close sent. `route` is the one the
    /// event came on: filled, the broker may already be parked.
    pub(super) fn note_lock_close(&mut self, event: &VenueEvent, route: Route) {
        let why = match event {
            // A refusal does not name its close. While another is on its
            // way, that one decides; the lock's may still fill.
            VenueEvent::Rejected(
                reason @ RejectReason::Venue {
                    request: Some(VenueRequest::Close),
                    ..
                },
            ) if self.closes_in_flight() == 0 => reason.to_string(),
            VenueEvent::Notice(notice @ VenueNotice::OutcomeUnknown { id: None }) => {
                notice.to_string()
            }
            // The link is every symbol's: only the lock's own says it here.
            VenueEvent::Notice(notice @ VenueNotice::LinkLost)
                if self.position_summary().is_some() =>
            {
                notice.to_string()
            }
            VenueEvent::Closed { .. } if self.position_summary().is_none() => {
                self.finish_lock_close(route);
                return;
            }
            _ => return,
        };
        self.raise_lock_close(&why, route);
    }

    fn closes_in_flight(&self) -> usize {
        let mut entries: Vec<OrderId> = Vec::new();
        self.venue().in_flight_entries(&mut entries);
        self.venue().in_flight().saturating_sub(entries.len())
    }

    /// This account holds nothing on `route`: the close of its symbol is done,
    /// and a notice that called the position open says so.
    fn finish_lock_close(&mut self, route: Route) {
        let Some((lock, close)) = self.followed_close(route) else {
            return;
        };
        if close.symbol != self.symbol {
            return;
        }
        lock.follow_close(route, None);
        if close.said {
            let symbol = close.symbol;
            self.say_lock_close(
                format!("{}: {symbol} is closed", route.word()),
                format!("The broker reports no open position in {symbol}."),
                true,
            );
        }
    }

    /// The lock's close on `route`, while it is followed.
    fn followed_close(&self, route: Route) -> Option<(LockHandle, FollowedClose)> {
        let lock = self.trading_lock().filter(|_| route.is_broker())?;
        let close = lock.followed_close(route)?;
        Some((lock.clone(), close))
    }

    /// The lock's close did not go through, for `why`. Said by the account on
    /// its symbol while the position shows there; by one on another symbol
    /// only while it holds nothing itself, so the event cannot be its own.
    fn raise_lock_close(&mut self, why: &str, route: Route) {
        let Some((lock, mut close)) = self.followed_close(route) else {
            return;
        };
        let here = close.symbol == self.symbol;
        if !close.on_its_way || here != self.position_summary().is_some() {
            return;
        }
        (close.on_its_way, close.said) = (false, true);
        let symbol = close.symbol.clone();
        lock.follow_close(route, Some(close));
        self.say_lock_close(
            format!("{}: {symbol} may still be open", route.word()),
            format!(
                "The trading lock tried to close {symbol}. {why}. The position may still be open and the lock does not try again: check the terminal and close it by hand there."
            ),
            false,
        );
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
        let route = self.route_kind();
        let Some(lock) = self.told_lock().cloned() else {
            return;
        };
        let asset = self.lock_at().asset.to_owned();
        let at = RouteAsset {
            route,
            asset: &asset,
        };
        // Flat by the broker's own report, however the position closed.
        if self.is_flat() && self.entry_block().is_none() {
            self.finish_lock_close(route);
        }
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
            if held && lock.flatten_due(at).is_some() && self.cannot_write() {
                let symbol = self.symbol.clone();
                self.say_lock_close(
                    format!("{}: {symbol} is open, nothing was sent", route.word()),
                    format!(
                        "The trading lock fired on {symbol}, but the broker link is down: nothing was sent. If the link returns, the lock sends the close. Close by hand in the terminal if you cannot wait."
                    ),
                    false,
                );
                let waits = FollowedClose {
                    symbol,
                    on_its_way: false,
                    said: true,
                };
                lock.follow_close(route, Some(waits));
            }
        }
        let Some(fired) = lock.flatten_due(at) else {
            return;
        };
        if self.flattened_for == Some(fired) || self.is_flat() || self.cannot_write() {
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
                        "The broker link is back and the trading lock sent its close of {symbol}. The position is open until it fills: check it in the terminal."
                    ),
                    true,
                );
            }
            let sent = FollowedClose {
                symbol,
                on_its_way: true,
                said,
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
            self.raise_lock_close(&why, route);
        }
        tracing::warn!(
            target: "quantick::trading_lock",
            schema_version = 1_u8,
            event_code = "TRADING_LOCK_AUTO_FLATTEN_SENT",
            route = route.id(),
            "the trading lock sent its flatten; the close is journaled when it fills"
        );
    }

    /// Whether the broker shown would refuse any write now: reconnecting,
    /// or its link not up.
    pub(super) fn cannot_write(&self) -> bool {
        self.broker_shown()
            && (self.entry_block() == Some(super::venues::RECONNECTING_BLOCK)
                || self.broker().map(BrokerVenue::link_state) != Some(LinkState::Up))
    }
}
