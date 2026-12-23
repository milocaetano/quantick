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

use quantick_trading::{BrokerVenue, LinkState, OrderId, RejectReason, VenueRequest};

use super::PaperAccount;
use crate::trading_lock::RouteAsset;

/// What the lock's notice adds on a broker route.
const SENT_ONCE: &str = " - the broker is asked once: if it refuses, close the position by hand";

/// What a refused close adds while the position is shown open.
const NOT_RESENT: &str =
    " - this close is not sent again: if the position is still open, close it by hand";

impl PaperAccount {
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
        // The venue's flatten cancels what is working; an entry still in
        // flight is cancelled first so it cannot open after the close.
        let mut entries: Vec<OrderId> = Vec::new();
        self.venue().in_flight_entries(&mut entries);
        for id in entries {
            let events = self.venue_mut().cancel(id);
            self.handle_events(events);
        }
        let _ = self.flatten();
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
