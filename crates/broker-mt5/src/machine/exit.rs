//! An exit pressed while an order is still on its way.
//!
//! Sent whole at once, it could cross that order at the exchange and open the
//! other side. So the part no order on its way can take is closed at once, and
//! the rest waits here: one close for what is open, once nothing is on its
//! way any more and the position was read again. That close is sent once,
//! whatever became of the first part; its refusal is said, never resent.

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
    /// Not finished before this told time: the terminal answered without
    /// knowing whether the order went out.
    pub(super) not_before: Option<i64>,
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

    /// Orders that may still change the position: side and size left. A
    /// resting one counts until it has a ticket to cancel it by, and only
    /// against the position it could take off.
    fn orders_on_their_way(&self) -> impl Iterator<Item = (Side, Decimal)> + '_ {
        let held = self.book.position().map(|open| open.side);
        let unanswered = (self.working.iter()).filter(move |order| {
            held.is_some_and(|side| side != order.side) && self.ids.ticket(order.id).is_none()
        });
        (self.entries.iter())
            .chain(unanswered)
            .map(|order| (order.side, order.quantity))
            .chain(
                self.unclaimed
                    .iter()
                    .map(|order| (order.side, order.quantity)),
            )
    }

    pub(super) fn entry_on_its_way(&self) -> bool {
        self.orders_on_their_way().next().is_some()
    }

    /// What orders on the other side may still take off `held`.
    pub(super) fn crossing_quantity(&self, held: Side) -> Decimal {
        self.orders_on_their_way()
            .filter(|(side, _)| *side != held)
            .fold(Decimal::ZERO, |sum, (_, quantity)| {
                sum.saturating_add(quantity)
            })
    }

    /// How much of `open` is surely held. The bridge reads the position before
    /// the deals, so a state can carry a fill and the position from before it:
    /// with something still taking it off, the smaller of the two is sure.
    pub(super) fn held(&self, open: &Position) -> Decimal {
        let booked = super::apply::signed(open.side, self.recon.booked);
        let crossed = !self.crossing_quantity(open.side).is_zero();
        // A close never takes off more than is held, so it leaves some booked.
        if crossed || (self.closes_sent() > 0 && booked > Decimal::ZERO) {
            return open.quantity.min(booked).max(Decimal::ZERO);
        }
        open.quantity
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

    /// Send the rest of a waiting exit, if it is time. After every line; only
    /// one that read the position (`read`) can finish it.
    pub(super) fn finish_exit(&mut self, read: bool) -> Vec<VenueEvent> {
        let Some((fence, not_before)) =
            (self.exit.as_ref()).map(|exit| (exit.fence, exit.not_before))
        else {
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
            && fence.is_none_or(|number| !self.requests.contains_key(&number))
            && not_before <= self.silence.clock;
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
        if !read || (!read_again && (exit.doubt || !current)) {
            return Vec::new();
        }
        self.exit = None;
        if self.book.position().is_none() {
            return Vec::new();
        }
        self.close(CloseAmount::All)
    }

    /// Stop waiting for what will not be answered any more.
    pub(super) fn give_up(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        let mut events = self.give_up_absent(now_ms);
        events.extend(self.give_up_entries(now_ms));
        events
    }

    /// While an exit waits, stop waiting for entries the broker gave no
    /// ticket for [`STALE_AFTER_MS`] after the press: the bridge refuses a
    /// request that old. One with a ticket is really at the exchange and is
    /// waited for until it fills or ends.
    fn give_up_entries(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        let Some(exit) = &mut self.exit else {
            return Vec::new();
        };
        let since = *exit.since.get_or_insert(now_ms);
        if exit.gave_up || now_ms.saturating_sub(since) < STALE_AFTER_MS {
            return Vec::new();
        }
        exit.gave_up = true;
        let lost: Vec<OrderId> = (self.entries.iter())
            .chain(&self.working)
            .map(|order| order.id)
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

    /// The terminal's answer to an order or a close does not say whether it
    /// went out: a waiting exit gives it time to show up.
    pub(super) fn doubt_answer(&mut self) {
        let until = self.expiry();
        if let Some(exit) = &mut self.exit {
            exit.not_before = until;
        }
    }

    /// An accepted order or close whose end this side was never told: the
    /// bridge follows a ticket only on the connection it was sent on. Neither
    /// listed nor filled for [`STALE_AFTER_MS`], its outcome is unknown.
    fn give_up_absent(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        let mut events = Vec::new();
        for ticket in self.absent.keys().copied().collect::<Vec<_>>() {
            let since = *(self.absent.entry(ticket).or_default()).get_or_insert(now_ms);
            if now_ms.saturating_sub(since) < STALE_AFTER_MS {
                continue;
            }
            self.absent.remove(&ticket);
            if let Some(volume) = self.closing.remove(&ticket) {
                self.close_tickets.remove(&ticket);
                self.abandon(Pending::Close { volume }, &mut events);
            } else if let Some(id) = self.ids.order(ticket) {
                self.ids.adopted.insert(ticket);
                self.abandon(Pending::Submit(id), &mut events);
            }
        }
        events
    }

    /// Which accepted tickets the state just read does not list. A terminal
    /// logged out lists nothing, which says nothing.
    pub(super) fn note_absent(&mut self, listed: &[OrderLine]) {
        if self.account.is_none() {
            return self.absent.clear();
        }
        let entries = (self.entries.iter()).filter_map(|order| self.ids.ticket(order.id));
        self.absent = (entries.chain(self.closing.keys().copied()))
            .filter(|ticket| listed.iter().all(|line| line.ticket != *ticket))
            .map(|ticket| (ticket, self.absent.get(&ticket).copied().flatten()))
            .collect();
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
        // An adopted ticket is one whose fills were read and whose size was
        // never known: the rest of it is still on its way.
        let known = self.close_tickets.contains(&line.ticket)
            || (self.ids.order(line.ticket).is_some() && !self.ids.adopted.contains(&line.ticket));
        if let Some(side) = side.filter(|_| !known) {
            self.unclaimed.push(Unclaimed { side, quantity });
        }
    }
}
