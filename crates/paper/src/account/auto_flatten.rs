//! The account's half of the trading lock's auto-flatten
//! (`crate::trading_lock::TradingLock::check_flatten`).
//!
//! Contract: on every print and every broker poll, once the venue's events
//! are handled, the account tells the lock its open result and asks whether
//! its route's day passed the limit by the overshoot. The lock fires once
//! per route and date. While the route is due, an account holding a
//! position or orders there cancels its in-flight entries and calls its own
//! [`PaperAccount::flatten`] — the path every flatten button takes — once
//! for that firing, never again while it is in flight or after it filled. A
//! broker route's flatten is claimed at the lock, since its one venue moves
//! between tabs; a simulator's is marked on its own account. A broker that
//! cannot take a write gets it once it can, since nothing reached it, and
//! one the broker refused or let expire is claimed and sent again, when
//! [`BrokerVenue::close_ready`] says no other close can be live.
//! Warn mode only says so. Nothing but prints and polls reaches it; no
//! control-plane call can fire it.

use quantick_trading::{BrokerVenue, LinkState, OrderId};

use super::PaperAccount;
use crate::trading_lock::RouteAsset;

impl PaperAccount {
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
            self.set_toast(format!("{}: {sentence}", route.word()));
        }
        let Some(fired) = lock.flatten_due(at) else {
            return;
        };
        if self.is_flat() || self.cannot_write() {
            return;
        }
        if route.is_broker() {
            let failed = (self.broker())
                .filter(|broker| broker.close_ready())
                .map(BrokerVenue::closes_failed);
            if !failed.is_some_and(|failed| lock.claim_flatten(at, failed)) {
                return;
            }
        } else if self.flattened_for.replace(fired) == Some(fired) {
            return;
        }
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
