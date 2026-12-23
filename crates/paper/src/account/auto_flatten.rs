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
use crate::trading_lock::{LockHandle, RouteAsset};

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
}

impl PaperAccount {
    /// Follow the close the lock sent through `event`: filled, it is done;
    /// refused, or left without an answer or a link, it raises
    /// [`LockCloseNotice`], once for each close sent.
    pub(super) fn note_lock_close(&mut self, event: &VenueEvent) {
        let why = match event {
            VenueEvent::Rejected(
                reason @ RejectReason::Venue {
                    request: Some(VenueRequest::Close),
                    ..
                },
            ) => reason.to_string(),
            VenueEvent::Notice(
                notice @ (VenueNotice::LinkLost | VenueNotice::OutcomeUnknown { id: None }),
            ) => notice.to_string(),
            VenueEvent::Closed { .. } if self.position_summary().is_none() => {
                if let Some((lock, route, symbol)) = self.unsettled_close()
                    && symbol == self.symbol
                {
                    lock.settle_close(route);
                }
                return;
            }
            _ => return,
        };
        self.raise_lock_close(&why);
    }

    /// The close the lock sent on this route and nobody saw through yet.
    fn unsettled_close(&self) -> Option<(LockHandle, Route, String)> {
        let route = self.route_kind();
        let lock = self.trading_lock().filter(|_| route.is_broker())?;
        let symbol = lock.unsettled_close(route)?;
        Some((lock.clone(), route, symbol))
    }

    fn raise_lock_close(&mut self, why: &str) {
        let Some((lock, route, symbol)) = self.unsettled_close() else {
            return;
        };
        // On another symbol now, this account cannot say how that one stands.
        if symbol == self.symbol && self.position_summary().is_none() {
            return;
        }
        lock.settle_close(route);
        self.outbox.lock_close = Some(LockCloseNotice {
            title: format!("{}: {symbol} may still be open", route.word()),
            message: format!(
                "The trading lock tried to close {symbol}. {why}. The position may still be open and the lock does not try again: check the terminal and close it by hand there."
            ),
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
        if self.flattened_for == Some(fired) || self.is_flat() || self.cannot_write() {
            return;
        }
        if route.is_broker() && !lock.claim_flatten(at) {
            return;
        }
        self.flattened_for = Some(fired);
        if route.is_broker() && self.position_summary().is_some() {
            lock.close_sent(route, &self.symbol);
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
            self.raise_lock_close(&why);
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
