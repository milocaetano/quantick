//! An exit pressed while an order is still on its way.
//!
//! Sent whole at once, it could cross that order at the exchange and open the
//! other side. So the part no order on its way can take is closed at once, and
//! the rest waits here: one close for what is open, once nothing is on its
//! way any more and the position was read again. The rest is sent once; a
//! refusal is said, never resent.

use quantick_engine::Side;
use quantick_trading::{CloseAmount, OrderId, Position, RejectReason, VenueEvent, VenueNotice};
use rust_decimal::Decimal;

use super::{BrokerCore, EXIT_WAITS, Pending, STALE_AFTER_MS};
use crate::wire::{OrderLine, Request};

/// What is left of an exit. See the module doc.
#[derive(Debug, Default)]
pub(super) struct WaitingExit {
    /// The told time of the press.
    since: Option<i64>,
    /// Entries still without a ticket were given up on.
    gave_up: bool,
    /// The request sent after giving up: the bridge answers in order, so its
    /// answer proves that nothing older is still to be executed.
    fence: Option<u64>,
    /// An outcome is unknown: only a position read later counts.
    pub(super) doubt: bool,
    /// The state count when nothing was on its way any more.
    quiet_at: Option<u64>,
}

/// An own market order the broker lists that this side is not waiting for:
/// its answer was lost, or it is from an earlier run.
#[derive(Debug)]
pub(super) struct Unclaimed {
    side: Side,
    quantity: Decimal,
}

impl BrokerCore {
    /// Whether an exit still waits to be finished.
    #[must_use]
    pub fn exit_waits(&self) -> bool {
        self.exit.is_some()
    }

    /// Whether a market order may still change the position.
    pub(super) fn entry_on_its_way(&self) -> bool {
        !self.entries.is_empty() || !self.unclaimed.is_empty()
    }

    /// What market orders on the other side may still take off `held`.
    pub(super) fn crossing_quantity(&self, held: Side) -> Decimal {
        (self
            .entries
            .iter()
            .map(|order| (order.side, order.quantity)))
        .chain(
            self.unclaimed
                .iter()
                .map(|order| (order.side, order.quantity)),
        )
        .filter(|(side, _)| *side != held)
        .fold(Decimal::ZERO, |sum, (_, quantity)| {
            sum.saturating_add(quantity)
        })
    }

    /// How much of `open` is surely held. The bridge reads the position before
    /// the deals, so a state can carry a fill and the position from before it:
    /// with an order still crossing it, the smaller of the two is the sure one.
    pub(super) fn held(&self, open: &Position) -> Decimal {
        if self.crossing_quantity(open.side).is_zero() {
            return open.quantity;
        }
        let booked = super::apply::signed(open.side, self.recon.booked);
        open.quantity.min(booked).max(Decimal::ZERO)
    }

    /// Close what no order on its way can take, and let the rest wait.
    pub(super) fn exit_in_parts(&mut self) -> Vec<VenueEvent> {
        let safe = match (self.book.position(), self.position_ticket) {
            (Some(open), Some(ticket)) if self.entry_on_its_way() => {
                let taken =
                    (self.closing_quantity()).saturating_add(self.crossing_quantity(open.side));
                Some((ticket, self.held(open).saturating_sub(taken)))
            }
            _ => None,
        };
        let safe = safe.filter(|(_, volume)| *volume > Decimal::ZERO);
        if let Some((ticket, volume)) = safe {
            self.send_close(ticket, volume);
        }
        if self.exit.is_none() {
            self.exit = Some(WaitingExit {
                since: self.silence.clock,
                ..WaitingExit::default()
            });
            return vec![VenueEvent::Notice(VenueNotice::ExitWaits)];
        }
        if safe.is_none() {
            return vec![VenueEvent::Rejected(RejectReason::Blocked(EXIT_WAITS))];
        }
        Vec::new()
    }

    /// Send the rest of a waiting exit, if it is time. After every line.
    pub(super) fn finish_exit(&mut self) -> Vec<VenueEvent> {
        let Some(fence) = self.exit.as_ref().map(|exit| exit.fence) else {
            return Vec::new();
        };
        if self.kill.latched {
            // The bridge's sweep closes everything until nothing is open.
            self.exit = None;
            return Vec::new();
        }
        let quiet = self.write_block().is_none()
            && !self.entry_on_its_way()
            && self.closes_sent() == 0
            && fence.is_none_or(|number| !self.requests.contains_key(&number));
        let shown = (self.book.position()).map_or(Decimal::ZERO, |open| {
            super::apply::signed(open.side, open.quantity)
        });
        // Not the position from before the last fill (see [`Self::held`]).
        let current = shown == self.recon.booked;
        let reads = self.state_reads;
        let Some(exit) = &mut self.exit else {
            return Vec::new();
        };
        if !quiet {
            exit.quiet_at = None;
            return Vec::new();
        }
        let read_again = *exit.quiet_at.get_or_insert(reads) != reads;
        if !read_again && (exit.doubt || !current) {
            return Vec::new();
        }
        self.exit = None;
        if self.book.position().is_none() {
            return Vec::new();
        }
        self.close(CloseAmount::All)
    }

    /// While an exit waits, stop waiting for entries the broker gave no
    /// ticket for [`STALE_AFTER_MS`] after the press: the bridge refuses a
    /// request that old. One with a ticket is really at the exchange and is
    /// waited for until it fills or ends.
    pub(super) fn give_up_entries(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        let Some(exit) = &mut self.exit else {
            return Vec::new();
        };
        let since = *exit.since.get_or_insert(now_ms);
        if exit.gave_up || now_ms.saturating_sub(since) < STALE_AFTER_MS {
            return Vec::new();
        }
        exit.gave_up = true;
        let lost: Vec<OrderId> = (self.entries.iter().map(|order| order.id))
            .filter(|id| self.ids.ticket(*id).is_none())
            .collect();
        if lost.is_empty() {
            return Vec::new();
        }
        let mut events = Vec::new();
        for id in lost {
            self.requests
                .retain(|_, request| !matches!(request.pending, Pending::Submit(of) if of == id));
            self.abandon(Pending::Submit(id), &mut events);
        }
        let fence = self.next_request;
        let symbol = self.config.symbol.clone();
        self.queue(Pending::Watch, &Request::Watch { symbol });
        if let Some(exit) = &mut self.exit {
            exit.fence = Some(fence);
        }
        events
    }

    /// The view the exit was pressed on is gone: it is not finished, on this
    /// symbol or any other, and that is said.
    pub(super) fn drop_exit(&mut self, events: &mut Vec<VenueEvent>) {
        if self.exit.take().is_some() {
            events.push(VenueEvent::Notice(VenueNotice::ExitDropped));
        }
    }

    /// Keep an own market order the broker lists and this side does not know.
    pub(super) fn note_market_order(
        &mut self,
        line: &OrderLine,
        side: Option<Side>,
        quantity: Decimal,
    ) {
        let known =
            self.close_tickets.contains(&line.ticket) || self.ids.order(line.ticket).is_some();
        if let Some(side) = side.filter(|_| !known) {
            self.unclaimed.push(Unclaimed { side, quantity });
        }
    }
}
