//! What was sent and is not settled, and the exit that respects it.
//!
//! One rule. Everything sent that may still change the position is known here
//! with its side and what is left of it ([`Unsettled`]): it is unanswered,
//! accepted and not filled, answered without saying whether it went out, or
//! listed by the broker and unknown here. An exit sends at once only what is
//! held less what those may still take off, and waits for the rest: one close
//! for what is open once nothing is unsettled and the position was read again.
//!
//! No wait is without an end: an order at the exchange fills or ends, and
//! everything else is given up on after [`STALE_AFTER_MS`]. The last close is
//! sent once; its refusal is said, never resent.
//!
//! While the account cannot be read, or the caller was away, nobody knows what
//! the trader does by hand: an exit [`STALE_AFTER_MS`] old by then is dropped
//! aloud, never sent.

use quantick_engine::Side;
use quantick_trading::{
    CancelReason, CloseAmount, Order, OrderId, Position, RejectReason, TradeOrigin, VenueEvent,
    VenueNotice,
};
use rust_decimal::Decimal;

use super::unlisted::Bound;
use super::{BrokerCore, EXIT_WAITS, Pending, STALE_AFTER_MS, accepted, unclear};
use crate::wire::{DealLine, KILL_HALTED, OrderLine, Reply, Request};

/// The volume of a flatten of a position that could not be read: more than
/// any position holds. The bridge closes what is open on the ticket, no more.
const WHOLE: Decimal = Decimal::from_parts(0, 0, 1_000, false, 0);

/// Whether `left` is of a [`WHOLE`] close, some of it filled or not.
pub(super) fn is_whole(left: Decimal) -> bool {
    left > Decimal::from(u64::MAX)
}

/// What is left of an exit. See the module doc.
#[derive(Debug, Default)]
pub(super) struct WaitingExit {
    /// Something was given up on: only a position read later counts.
    doubt: bool,
    /// The state count when nothing was unsettled any more.
    quiet_at: Option<u64>,
    /// A Flatten: a resting order that turns up meanwhile is cancelled too.
    pub(super) orders: bool,
    /// The told time of the last press.
    pressed: Option<i64>,
    /// The last told time at which the account could be traded.
    seen: Option<i64>,
    /// What was sent of it so far.
    pub(super) sent: Decimal,
    /// Only a hand's flatten waits: it never goes out over an unclear close.
    pub(super) by_hand: bool,
    /// Whose press it waits for.
    pub(super) hand: Option<TradeOrigin>,
    /// A close was already unclear at a press of it.
    pub(super) unclear: bool,
    /// Pressed over unclear closes: their share is not this exit's to send.
    pub(super) over: Option<unclear::Over>,
    pub(super) bound: Bound,
    /// Its position was not listed once: it goes by [`Self::bound`] since.
    pub(super) missed: bool,
    pub(super) unlisted_reads: u8,
}

impl WaitingExit {
    pub(super) fn pressed_at(now: Option<i64>, sent: Decimal, bound: Bound) -> Self {
        Self {
            bound,
            pressed: now,
            seen: now,
            sent,
            ..Self::default()
        }
    }
}

/// One order or close that may still change the position by `left`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Unsettled {
    pub(super) side: Side,
    pub(super) left: Decimal,
    pub(super) close: bool,
    /// The close's request, while no ticket names it.
    pub(super) request: Option<u64>,
}

impl Unsettled {
    /// An order, not a close by any answer.
    pub(super) fn is_order(&self) -> bool {
        !self.close && self.request.is_none()
    }
}

impl Unsettled {
    fn order(side: Side, left: Decimal) -> Self {
        Self {
            side,
            left,
            close: false,
            request: None,
        }
    }

    fn close(side: Side, left: Decimal) -> Self {
        Self {
            close: true,
            ..Self::order(side, left)
        }
    }

    fn of(self, request: u64) -> Self {
        Self {
            request: Some(request),
            ..self
        }
    }
}

/// A close the terminal accepted.
#[derive(Debug, Clone, Copy)]
pub(super) struct Closing {
    pub(super) side: Side,
    pub(super) left: Decimal,
    /// Reported filled: the next state's deals and position hold all of it.
    pub(super) filled: bool,
}

/// Orders and closes that are no other record's.
#[derive(Debug, Default)]
pub(super) struct Loose {
    /// Own market orders the broker lists and this side does not know.
    unclaimed: Vec<Unsettled>,
    /// Answered without saying whether they went out, and until when they may.
    doubted: Vec<(Unsettled, i64)>,
    /// Closes accepted without a ticket, by request: what no deal accounts for
    /// yet, and when that has to be said.
    pub(super) unticketed: Vec<(u64, Side, Decimal, i64)>,
    /// Accepted and resting tickets the last state did not list, and since
    /// when: one may have filled with its deal still to come.
    absent: std::collections::BTreeMap<u64, Option<i64>>,
    /// Orders cancelled since the position was read: it may lack a last fill.
    pub(super) just_cancelled: Vec<Unsettled>,
    /// An exit dropped while nothing could be pressed: said again on return.
    pub(super) dropped: Option<VenueNotice>,
}

impl BrokerCore {
    /// Whether an exit still waits to be finished.
    #[must_use]
    pub fn exit_waits(&self) -> bool {
        self.exit.is_some()
    }

    /// Everything that may still change the position. A resting order counts
    /// until it has a ticket, from its cancel to the answer, and while the
    /// broker neither lists it nor says how it ended.
    pub(super) fn unsettled(&self) -> impl Iterator<Item = Unsettled> + '_ {
        let resting = (self.working.iter()).filter(|order| {
            let Some(ticket) = self.ids.ticket(order.id) else {
                return true;
            };
            let absent = self.loose.absent.get(&ticket);
            let vanished = absent.is_some_and(|at| at.is_none() || !self.is_overdue(*at));
            vanished || self.cancel_sent(order.id)
        });
        let orders = (self.entries.iter()).chain(resting).map(|order| {
            // A fill whose deal is not read yet may not be in the
            // position shown either: it still counts.
            let left = self.ids.left.get(&order.id).copied();
            let most = left.unwrap_or_default().max(order.quantity);
            Unsettled::order(order.side, most)
        });
        let here = self.view_key();
        let sent = (self.requests.iter()).filter_map(move |(number, sent)| match &sent.pending {
            Pending::Close { side, volume, of } if *of == here => {
                Some(Unsettled::close(*side, *volume).of(*number))
            }
            _ => None,
        });
        let accepted =
            (self.closing.values()).map(|close| Unsettled::close(close.side, close.left));
        orders
            .chain(sent)
            .chain(accepted)
            .chain(self.loose.doubted.iter().map(|(doubted, _)| *doubted))
            .chain(self.loose.unclaimed.iter().copied())
    }

    pub(super) fn cancel_sent(&self, id: OrderId) -> bool {
        (self.requests.values())
            .any(|request| matches!(&request.pending, Pending::Cancel { id: of, .. } if *of == id))
    }

    /// What can leave `open` now, whatever the unsettled orders do. Beside a
    /// torn read the smaller of the two positions is the sure one.
    pub(super) fn free_to_close(&self, open: &Position) -> Decimal {
        (self.unsettled())
            .filter(|sent| sent.side != open.side || is_whole(sent.left))
            .fold(self.surely_held(open), |free, sent| {
                free.saturating_sub(sent.left)
            })
    }

    pub(super) fn surely_held(&self, open: &Position) -> Decimal {
        if self.torn {
            let booked = super::signed(open.side, self.recon.booked);
            open.quantity.min(booked).max(Decimal::ZERO)
        } else {
            open.quantity
        }
    }

    /// The position as shown, bought positive.
    pub(super) fn shown_net(&self) -> Decimal {
        (self.book.position()).map_or(Decimal::ZERO, |open| {
            super::signed(open.side, open.quantity)
        })
    }

    /// Whether a flatten pressed now must wait. While the kill switch is
    /// latched its sweep finishes the waiting exit, and a press goes through.
    pub(super) fn exit_must_wait(&self) -> bool {
        (self.exit_waits() && !self.sweeps_here())
            || self.torn
            || self.is_unlisted()
            || self.unsettled().next().is_some()
    }

    /// Ask for the cancel of every own resting order, once each.
    pub(super) fn cancel_resting(&mut self) {
        let ids: Vec<OrderId> = (self.working.iter().map(|order| order.id))
            .filter(|id| !self.cancel_sent(*id))
            .collect();
        for id in ids {
            self.cancel_working(id, CancelReason::Flatten);
        }
    }

    /// The exit that waits is a Flatten.
    pub(super) fn exit_takes_orders(&mut self) {
        if let Some(exit) = &mut self.exit {
            exit.orders = true;
        }
    }

    /// The exit that waits is a hand's from here on, or already was: its own
    /// flatten, or a Close, which is only ever pressed. A flatten that is not
    /// a hand's is the lock's to finish.
    pub(super) fn is_a_hands(&self) -> bool {
        (self.exit.as_ref()).is_none_or(|exit| exit.by_hand || !exit.orders)
    }

    /// `order` is cancelled; what it filled before may not be read yet.
    pub(super) fn note_cancelled(&mut self, order: &Order) {
        let left = self.ids.left.get(&order.id).copied().unwrap_or_default();
        let most = left.max(order.quantity);
        (self.loose.just_cancelled).push(Unsettled::order(order.side, most));
    }

    /// Cancel `id`, which the broker just listed, if a Flatten waits.
    pub(super) fn cancel_late(&mut self, id: OrderId) {
        if self.exit.as_ref().is_some_and(|exit| exit.orders) {
            self.cancel_working(id, CancelReason::Flatten);
        }
    }

    /// Close what no unsettled order can take, and let the rest wait: of a
    /// Flatten if it takes the `orders` too.
    pub(super) fn exit_in_parts(&mut self, orders: bool) -> Vec<VenueEvent> {
        let (bound, missing) = (self.bound(), self.is_unlisted());
        // With nothing unsettled the last close is about to be sent.
        let last = !self.torn && self.unsettled().next().is_none();
        let missed = missing || (self.bounded && !last);
        let doubt = self.exit.as_ref().is_some_and(|exit| exit.doubt);
        let part = match (self.book.position(), self.position_ticket) {
            (Some(open), Some(ticket)) if !last && !doubt => {
                let free = self.free_to_close(open);
                (free > Decimal::ZERO).then_some((ticket, open.side.opposite(), free))
            }
            _ => None,
        };
        if let Some((ticket, side, volume)) = part {
            self.send_close(ticket, side, volume);
        }
        let sent = part.map_or(Decimal::ZERO, |(.., volume)| volume);
        let now = self.silence.clock;
        let Some(exit) = &mut self.exit else {
            let exit = WaitingExit::pressed_at(now, sent, bound);
            self.exit = Some(WaitingExit {
                orders,
                missed,
                ..exit
            });
            if last && missing {
                return self.tell_unlisted();
            }
            return vec![VenueEvent::Notice(VenueNotice::ExitWaits)];
        };
        exit.sent += sent;
        exit.orders |= orders;
        if last && missing {
            // All that was unclear is settled: this press is for the whole.
            (exit.unclear, exit.over) = (false, None);
        }
        (exit.pressed, exit.seen) = (now, now);
        (exit.bound, exit.missed) = (bound, exit.missed || missed);
        if last && missing {
            return self.tell_unlisted();
        }
        if part.is_none() {
            return vec![VenueEvent::Rejected(RejectReason::Blocked(EXIT_WAITS))];
        }
        Vec::new()
    }

    /// Drop a waiting exit too old to be sent after a gap: the account out of
    /// reach with the press [`STALE_AFTER_MS`] old, or that long between two
    /// told times. One that waits for its position to be listed is dropped once
    /// away that long. With every line, before it is read, and every tick. While
    /// the account is in reach an exit has no age.
    pub(crate) fn drop_old_exit(&mut self) -> Vec<VenueEvent> {
        let away = self.write_block().is_some();
        let Some(exit) = &self.exit else {
            return Vec::new();
        };
        let mut events = Vec::new();
        // One that waits for the list knows what it may close, however late.
        let ages = away && !exit.missed;
        if self.is_overdue(if ages { exit.pressed } else { exit.seen }) {
            self.drop_exit(&mut events);
            if let (true, [VenueEvent::Notice(said)]) = (away, events.as_slice()) {
                self.loose.dropped = Some(said.clone());
            }
        } else if let (false, Some(exit)) = (away, &mut self.exit) {
            exit.seen = self.silence.clock;
        }
        events
    }

    /// Say a drop again with the first position read after it: the trader can
    /// press only now.
    pub(super) fn say_dropped(&mut self) -> Option<VenueEvent> {
        self.write_block().is_none().then_some(())?;
        let said = self.loose.dropped.take()?;
        (self.may_be_open() || self.is_unlisted()).then_some(VenueEvent::Notice(said))
    }

    /// Send the rest of a waiting exit, if it is time. After every line; only
    /// one that read the position (`read`) can finish it.
    pub(super) fn finish_exit(&mut self, read: bool) -> Vec<VenueEvent> {
        // The bridge answers in order: a watch answered proves that nothing
        // sent before it is still to be executed.
        let watching = (self.requests.values()).any(|request| {
            matches!(request.pending, Pending::Watch) && !self.is_overdue(request.sent)
        });
        let in_reach = self.write_block().is_none();
        let quiet = in_reach && !watching && self.unsettled().next().is_none();
        let (reads, swept) = (self.state_reads, self.sweeps_here());
        let (open, unknown) = (self.may_be_open(), self.position_unknown());
        let unclear = self.unclear().next().is_some();
        let (once_more, held) = (self.reads_once_more(), self.shown_net().abs());
        let Some(exit) = &mut self.exit else {
            return Vec::new();
        };
        if in_reach {
            // Back in time: from here on it has no age.
            exit.seen = self.silence.clock;
        }
        if !quiet {
            exit.quiet_at = None;
            return Vec::new();
        }
        if self.torn {
            // Not on this state; the next whole one still counts as later.
            return Vec::new();
        }
        let read_again = *exit.quiet_at.get_or_insert(reads) != reads;
        if !read || (exit.doubt && !read_again) {
            return Vec::new();
        }
        if let Some(events) = self.wait_for_the_list() {
            return events;
        }
        let Some(exit) = &mut self.exit else {
            return Vec::new();
        };
        if open && swept {
            // The bridge's sweep closes it; if the latch is cleared first,
            // the exit is still here.
            exit.quiet_at = None;
            exit.doubt = true;
            return Vec::new();
        }
        if open && once_more && exit.over.is_some() {
            return Vec::new();
        }
        self.bounded = exit.missed;
        let most = exit.missed.then(|| exit.bound.net.abs());
        // Something came after the press, and stays.
        let added = !unknown && most.is_some_and(|most| held > most);
        if let (true, false, Some(over)) = (open, unknown, exit.over.take()) {
            let mut events = Vec::new();
            let rest = self.finish_over(&over, most);
            if let (Some(rest), Some(exit)) = (rest, &mut self.exit) {
                exit.sent += rest;
            }
            if rest.is_none() || added {
                self.drop_exit(&mut events);
            }
            self.exit = None;
            return events;
        }
        if (unknown && !exit.orders) || (open && exit.by_hand && (exit.unclear || unclear)) {
            // A Close has no size now, as when it is pressed. Over an unclear
            // close, even one settled since, a hand presses again.
            let mut events = Vec::new();
            self.drop_exit(&mut events);
            return events;
        }
        exit.sent += most.unwrap_or_default();
        self.flattens |= exit.orders;
        let mut said = Vec::new();
        if added {
            self.drop_exit(&mut said);
        }
        self.exit = None;
        let mut events = self.close_whatever_is_open(most);
        events.append(&mut said);
        events
    }

    /// The close of a flatten once nothing is unsettled. A position that could
    /// not be read is closed by its ticket alone. `most` bounds it.
    pub(super) fn close_whatever_is_open(&mut self, most: Option<Decimal>) -> Vec<VenueEvent> {
        match self.position_ticket {
            Some(ticket) if self.position_unknown() => {
                // The side is for the record only: the bridge takes the
                // position's own.
                let short = self.recon.booked.is_sign_negative();
                let side = if short { Side::Buy } else { Side::Sell };
                self.send_close(ticket, side, most.unwrap_or(WHOLE));
                Vec::new()
            }
            _ if self.book.position().is_some() => {
                self.close(most.map_or(CloseAmount::All, CloseAmount::Partial))
            }
            _ => self.say_if_changing(),
        }
    }

    /// Whether a request sent at `sent` is too old to be executed any more.
    fn is_overdue(&self, sent: Option<i64>) -> bool {
        match (sent, self.silence.clock) {
            (Some(sent), Some(now)) => now.saturating_sub(sent) >= STALE_AFTER_MS,
            _ => true,
        }
    }

    /// Stop waiting for what will not be answered any more.
    pub(super) fn give_up(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        let doubted = self.loose.doubted.len();
        self.loose.doubted.retain(|(_, until)| now_ms < *until);
        if self.loose.doubted.len() < doubted {
            self.doubt_exit();
        }
        let mut events = self.give_up_absent(now_ms);
        events.extend(self.give_up_unticketed(now_ms));
        events.extend(self.give_up_unanswered());
        events.extend(self.say_uncounted());
        events
    }

    /// The request of this session that `deal` names.
    pub(super) fn named_by(&self, deal: &DealLine) -> Option<u64> {
        self.request_number(deal.comment.as_deref()?)
    }

    /// Follow a close whose answer named no ticket: if the exchange drops it,
    /// nothing else says so.
    pub(super) fn follow_unticketed(&mut self, request: u64, side: Side, volume: Decimal) {
        if let Some(now) = self.silence.clock {
            let until = now.saturating_add(STALE_AFTER_MS);
            self.loose.unticketed.push((request, side, volume, until));
        }
    }

    /// An own deal no known order explains. One that names its `request` is
    /// that one's alone. Without a name, and with another order in doubt on its
    /// side, it may be that one's, so it settles nothing here.
    pub(super) fn fill_unticketed(
        &mut self,
        request: Option<u64>,
        side: Side,
        quantity: Decimal,
        deal: u64,
    ) {
        let doubted = self.loose.doubted.iter().filter(|(of, _)| of.side == side);
        let closes = (self.loose.unticketed.iter()).filter(|(_, of, ..)| *of == side);
        if request.is_none() && doubted.count() > closes.count() {
            return;
        }
        let mut filled = quantity;
        self.loose.unticketed.retain_mut(|(close, of, left, _)| {
            if *of == side && request.is_none_or(|request| request == *close) {
                let part = filled.min(*left);
                if let Some(sent) = self.closes.get_mut(close) {
                    sent.count(deal, part);
                }
                *left -= part;
                filled -= part;
            }
            !left.is_zero()
        });
        if request.is_none() && filled < quantity {
            self.nameless = true;
        }
    }

    fn give_up_unticketed(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        let mut events = Vec::new();
        let known_flat = self.account.is_some() && !self.may_be_open();
        for (request, side, volume, until) in std::mem::take(&mut self.loose.unticketed) {
            if now_ms < until {
                (self.loose.unticketed).push((request, side, volume, until));
            } else if !known_flat {
                let of = self.view_key();
                self.abandon(Pending::Close { side, volume, of }, &mut events);
            }
        }
        events
    }

    /// Whether the state just read is half of a fill: it carried `new_deals`
    /// and shows a position they do not explain. For [`STALE_AFTER_MS`] at
    /// most, however many such states follow each other.
    pub(super) fn note_torn(&mut self, new_deals: bool) {
        if self.account.is_none() {
            self.torn = false;
            return;
        }
        // Not read, the position cannot explain them either.
        let unknown = self.position_unknown();
        let unbooked = self.shown_net() - self.recon.booked;
        let unexplained = !unbooked.is_zero() && unbooked != self.unbooked;
        let half_read = new_deals && (unknown || unexplained);
        let since = self.torn_since.or(self.silence.clock);
        self.torn_since = since.filter(|_| half_read);
        self.torn = half_read && !self.is_overdue(since);
        if unknown {
            return;
        }
        // While something is unsettled its deals may only be late: what they
        // leave unexplained for now is no lasting difference.
        let lasting = self.unsettled().next().is_none();
        if !self.torn && (lasting || half_read || unbooked.is_zero()) {
            self.unbooked = unbooked;
        } else if self.torn {
            self.torn_by = unbooked - self.unbooked;
            // The difference known before was that of deals now read.
            self.unbooked = Decimal::ZERO;
        }
    }

    /// What to say of a close sized now: after [`STALE_AFTER_MS`] of half-read
    /// states it goes by the position shown, and that may be behind.
    pub(super) fn say_if_changing(&self) -> Vec<VenueEvent> {
        let changing = self.torn_since.is_some() && !self.torn;
        let said = changing.then_some(VenueEvent::Notice(VenueNotice::CloseWhileChanging));
        said.into_iter().collect()
    }

    /// The bridge refuses a request that old ([`Self::expiry`]), and it is
    /// asked to answer once more before a waiting exit is finished.
    fn give_up_unanswered(&mut self) -> Vec<VenueEvent> {
        let late: Vec<u64> = (self.requests.iter())
            .filter(|(_, request)| {
                request.pending.request().is_some()
                    && request.sent.is_some()
                    && self.is_overdue(request.sent)
            })
            .map(|(number, _)| *number)
            .collect();
        let mut events = Vec::new();
        for number in &late {
            if let Some(request) = self.requests.remove(number) {
                self.abandon(request.pending, &mut events);
            }
        }
        if !late.is_empty() {
            let symbol = self.config.symbol.clone();
            self.queue(Pending::Watch, &Request::Watch { symbol });
        }
        events
    }

    /// An outcome is unknown from here on.
    pub(super) fn doubt_exit(&mut self) {
        if let Some(exit) = &mut self.exit {
            exit.doubt = true;
        }
    }

    /// The terminal's answer does not say whether `pending` went out: it may
    /// for as long as a request may.
    pub(super) fn doubt_answer(&mut self, number: u64, pending: &Pending) {
        let sent = match pending {
            Pending::Submit(id) => (self.entries.iter().chain(&self.working))
                .find(|order| order.id == *id)
                .map(|order: &Order| Unsettled::order(order.side, order.quantity)),
            Pending::Close { side, volume, of } if *of == self.view_key() => {
                // Not a plain close: a flatten beside it waits.
                Some(Unsettled::order(*side, *volume).of(number))
            }
            _ => None,
        };
        if let (Some(sent), Some(now)) = (sent, self.silence.clock) {
            let until = now.saturating_add(STALE_AFTER_MS);
            self.loose.doubted.push((sent, until));
        }
    }

    /// An accepted order or close whose end this side was never told: the
    /// bridge follows a ticket only on the connection it was sent on. Neither
    /// listed nor filled for [`STALE_AFTER_MS`], its outcome is unknown.
    fn give_up_absent(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        let mut gone = Vec::new();
        self.loose.absent.retain(|ticket, since| {
            let since = *since.get_or_insert(now_ms);
            // A resting order stays shown, for the reconciliation to report.
            let resting = (self.working.iter()).any(|o| self.ids.ticket(o.id) == Some(*ticket));
            let over = !resting && now_ms.saturating_sub(since) >= STALE_AFTER_MS;
            if over {
                gone.push(*ticket);
            }
            !over
        });
        let mut events = Vec::new();
        for ticket in gone {
            if let Some(Closing { side, left, .. }) = self.closing.remove(&ticket) {
                self.close_tickets.remove(&ticket);
                let of = self.view_key();
                let close = Pending::Close {
                    side,
                    volume: left,
                    of,
                };
                self.abandon(close, &mut events);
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
            return self.count_absent_anew();
        }
        let entries = (self.entries.iter().chain(&self.working))
            .filter_map(|order| self.ids.ticket(order.id));
        let closes = (self.closing.iter())
            .filter(|(_, close)| !close.filled)
            .map(|(ticket, _)| *ticket);
        self.loose.absent = (entries.chain(closes))
            .filter(|ticket| listed.iter().all(|line| line.ticket != *ticket))
            .map(|ticket| (ticket, self.loose.absent.get(&ticket).copied().flatten()))
            .collect();
    }

    /// The link or the login is gone: absence, and how long states are half
    /// read, are counted from its return.
    pub(super) fn count_absent_anew(&mut self) {
        self.loose.absent.clear();
        self.torn_since = None;
    }

    /// The view the exit was pressed on is gone, or the exit is too old: it is
    /// not finished, on this symbol or any other, and that is said.
    pub(super) fn drop_exit(&mut self, events: &mut Vec<VenueEvent>) {
        if let Some(WaitingExit { sent, orders, .. }) = self.exit.take() {
            let said = if sent.is_zero() {
                VenueNotice::ExitDropped
            } else {
                VenueNotice::ExitCut { sent }
            };
            self.keep_unsent(self.view_key(), said.to_string(), orders);
            events.push(VenueEvent::Notice(said));
        }
    }

    /// Nothing sent on the symbol or account left behind counts on the next.
    pub(super) fn forget_unsettled(&mut self) {
        self.loose = Loose::default();
        self.torn = false;
        self.torn_since = None;
        self.unbooked = Decimal::ZERO;
    }

    /// A new list of the broker's orders is about to be read.
    pub(super) fn forget_unclaimed(&mut self) {
        self.loose.unclaimed.clear();
    }

    /// Whether a deal of an unknown order on `side` may be one of these.
    pub(super) fn may_be_loose(&self, side: Side) -> bool {
        let doubted = self.loose.doubted.iter().map(|(doubted, _)| doubted);
        (doubted.chain(&self.loose.unclaimed)).any(|sent| sent.side == side)
    }

    /// Whether a deal of an unknown order may be the unticketed entry `id`'s:
    /// it was accepted without a ticket, or was asked about again and nothing
    /// `loose` is on its side.
    pub(super) fn may_be_answered_by_deal(&self, id: OrderId, loose: bool) -> bool {
        (self.requests.values()).any(|request| {
            matches!(request.pending, Pending::Submit(of) if of == id)
                && (request.line.is_empty() || (request.asked_again && !loose))
        })
    }

    pub(super) fn forget_submit(&mut self, id: OrderId) {
        (self.requests)
            .retain(|_, request| !matches!(request.pending, Pending::Submit(of) if of == id));
    }

    /// Keep an own market order the broker lists and this side does not know.
    pub(super) fn note_market_order(
        &mut self,
        line: &OrderLine,
        side: Option<Side>,
        quantity: Decimal,
    ) {
        // An adopted ticket is one whose fills were read and whose size was
        // never known: the rest of it is still to come.
        let known = self.close_tickets.contains(&line.ticket)
            || (self.ids.order(line.ticket).is_some() && !self.ids.adopted.contains(&line.ticket));
        if let Some(side) = side.filter(|_| !known) {
            let named = (line.comment.as_deref()).and_then(|name| self.request_number(name));
            let own = named.filter(|number| self.closes.contains_key(number));
            let listed = Unsettled::order(side, quantity);
            (self.loose.unclaimed).push(own.map_or(listed, |close| listed.of(close)));
        }
    }
}

/// The return codes that say the request was not carried out, from
/// <https://www.mql5.com/en/docs/constants/errorswarnings/enum_trade_return_codes>.
/// Every other one leaves it open, among them an error while processing
/// (`10011`), a timeout (`10012`), a changed order state (`10023`), a request
/// locked for processing (`10028`) and a lost trade server (`10031`).
const REFUSED_RETCODES: [i64; 32] = [
    10004, 10006, 10007, 10013, 10014, 10015, 10016, 10017, 10018, 10019, 10020, 10021, 10022,
    10024, 10026, 10027, 10029, 10030, 10032, 10033, 10034, 10035, 10036, 10038, 10039, 10040,
    10041, 10042, 10043, 10044, 10045, 10046,
];

/// How the bridge words an `order_send` with no result, before the code of
/// the package's `last_error`.
const NO_RESULT: &str = "order_send returned nothing (";

/// The `last_error` codes that name a call never made: invalid arguments and
/// auto-trading disabled. The others are failures on the way, or say nothing.
/// <https://www.mql5.com/en/docs/python_metatrader5/mt5lasterror_py>
const NEVER_CALLED: [&str; 2] = ["-2)", "-8)"];

/// What the bridge says of a request it refused before `order_send`. The
/// texts are pinned on both sides by `bridge/mt5/tests/unsent_refusals.json`.
const UNSENT: [&str; 11] = [
    "not executed",
    "is not open: nothing to close",
    "the terminal has no tick to",
    "the terminal has no symbol information for",
    "unknown request type",
    " is missing",
    " must be one of ",
    " is not a number",
    " must be greater than zero",
    " must be a whole number",
    " must be whole milliseconds",
];

/// Whether the answer leaves open if the request went out: neither carried
/// out nor one of the refusals listed above.
pub(super) fn unsure(reply: &Reply) -> bool {
    let error = reply.error.as_deref().unwrap_or_default();
    let refused = match (reply.retcode, error.strip_prefix(NO_RESULT)) {
        (Some(code), _) => REFUSED_RETCODES.contains(&code),
        (None, Some(cause)) => NEVER_CALLED.iter().any(|code| cause.starts_with(code)),
        (None, None) => {
            reply.code.as_deref() == Some(KILL_HALTED)
                || UNSENT.iter().any(|said| error.contains(said))
        }
    };
    !refused && !accepted(reply.retcode)
}
