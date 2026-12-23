//! How this side's closes ended, so that one the broker never carried out can
//! be sent again and no position ever has two live ones.
//!
//! Contract: a close is ready to send when none is on its way, no earlier one
//! is in doubt, the position was read again after the last one failed, and
//! [`RETRY_AFTER_MS`] passed since. A close that was given up on, or that the
//! terminal could not answer for, is in doubt until its own late answer
//! comes, or until a position read more than [`DOUBT_MS`] later still shows
//! it open: by then its request expired at the bridge.

use std::collections::BTreeMap;

use rust_decimal::Decimal;

use super::{BrokerCore, accepted};
use crate::wire::{self, Reply};

/// The wait between a close that failed and the next one.
pub const RETRY_AFTER_MS: i64 = 5_000;
/// How long a close with no answer may still turn out to have worked.
pub const DOUBT_MS: i64 = 60_000;
/// Return codes that do not say whether the order went: a processing error
/// and a timeout at the trade server.
const UNCLEAR_RETCODES: [i64; 2] = [10011, 10012];

#[derive(Debug)]
struct Doubt {
    volume: Decimal,
    /// When it may end; from the first time told while there is none.
    until: Option<i64>,
    /// That time passed: the next position read decides.
    ripe: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Closes {
    /// Closes that ended without taking off what they asked.
    pub(crate) failed: u64,
    /// The position must be read again before the next close.
    unread: bool,
    retry_at: Option<i64>,
    /// Closes with an unknown outcome, by request number.
    doubts: BTreeMap<u64, Doubt>,
}

impl Closes {
    pub(super) fn fail(&mut self, now: Option<i64>) {
        self.failed = self.failed.saturating_add(1);
        self.unread = true;
        self.retry_at = now.map(|now| now.saturating_add(RETRY_AFTER_MS));
    }

    pub(super) fn doubt(&mut self, number: u64, volume: Decimal, now: Option<i64>) {
        let doubt = Doubt {
            volume,
            until: now.map(|now| now.saturating_add(DOUBT_MS)),
            ripe: false,
        };
        self.doubts.insert(number, doubt);
    }

    /// The late answer to a close in doubt: what it was to take off.
    pub(super) fn settle_doubt(&mut self, number: u64) -> Option<Decimal> {
        Some(self.doubts.remove(&number)?.volume)
    }

    /// The time, after a drain: only what arrives from here on is newer than
    /// a doubt that ran out.
    pub(super) fn ripen(&mut self, now_ms: i64) {
        for doubt in self.doubts.values_mut() {
            let until = *(doubt.until).get_or_insert(now_ms.saturating_add(DOUBT_MS));
            doubt.ripe |= now_ms >= until;
        }
    }

    /// A state said whether the position is `open`.
    pub(super) fn position_read(&mut self, open: bool, now: Option<i64>) {
        self.unread = false;
        let before = self.doubts.len();
        self.doubts.retain(|_, doubt| open && !doubt.ripe);
        if open && self.doubts.len() < before {
            self.fail(now);
            // This read is the later look a failed close waits for.
            self.unread = false;
        }
    }

    /// Another symbol: its closes are not this one's.
    pub(super) fn forget_symbol(&mut self) {
        self.unread = false;
        self.doubts.clear();
    }
}

impl BrokerCore {
    /// What the bridge said about close `number`, for `volume`.
    pub(super) fn close_answered(&mut self, number: u64, volume: Decimal, reply: &Reply) {
        let now = self.silence.clock;
        // `unknown`: a bridge that lost its memory; the one before it may have
        // sent the order.
        let unclear = reply.unknown
            || reply.code.as_deref() == Some(wire::NO_ANSWER)
            || (reply.retcode).is_some_and(|code| UNCLEAR_RETCODES.contains(&code));
        if accepted(reply.retcode) && reply.order != 0 {
            self.closing.insert(reply.order, volume);
            self.close_tickets.insert(reply.order);
        } else if accepted(reply.retcode) || unclear {
            // Accepted with no order to follow, or not answered for.
            self.closes.doubt(number, volume, now);
        } else {
            self.closes.fail(now);
        }
    }

    /// Whether a close sent now would be the only live one. See the module
    /// contract.
    #[must_use]
    pub fn close_ready(&self) -> bool {
        self.write_block().is_none()
            && self.closing_quantity().is_zero()
            && self.closes.doubts.is_empty()
            && !self.closes.unread
            && (self.closes.retry_at).is_none_or(|at| self.silence.clock >= Some(at))
    }
}
