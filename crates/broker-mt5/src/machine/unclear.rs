//! The closes sent, each kept by its request until it is settled: by an answer
//! that says it did not go out, by its deals, or by its order's end; and until
//! its account's deals are read, or its result would be taken as history. One that
//! nothing else here follows is unclear: it may still fill, and beside a second
//! close it would open the other side. Time settles nothing. What no close
//! covers can go at once: with all of them filled it ends flat.
//!
//! Only a press asks here: Flatten, Close, Close 50% and Reverse. The kill
//! switch and the trading lock have nobody to ask.

use std::collections::BTreeSet;

use quantick_engine::Side;
use quantick_trading::broker::UNCLEAR_CLOSE;
use quantick_trading::{
    AccountFacts, CloseAmount, OrderIntent, Position, TradeMode, TradeOrigin, VenueEvent,
    VenueNotice, VenueRequest,
};
use rust_decimal::Decimal;

use super::apply::{NOT_COUNTED, refusal};
use super::exit::{Unsettled, WaitingExit, is_whole, unsure};
use super::left::AssetKey;
use super::{BrokerCore, CLOSE_PENDING, ORDER_CROSSES, PRESS_AFTER_ORDER, Pending, accepted};
use crate::wire::{self, DealLine, Reply, State};

/// How a close's order ends with nothing more to fill. `filled` waits for one
/// of its deals.
const DEAD: [&str; 4] = ["canceled", "expired", "rejected", "partial"];

/// A flatten waiting over the closes sent before its press, one of them
/// unclear.
#[derive(Debug)]
pub(super) struct Over {
    /// The position's side then.
    side: Side,
    closes: BTreeSet<u64>,
    /// What of them ended without filling: a hand presses again for it.
    unfilled: Decimal,
}

#[derive(Debug)]
pub(super) struct SentClose {
    of: Option<AssetKey>,
    /// Sent before any mode was read: it may be out on any account of this
    /// login and server.
    any_mode: bool,
    side: Side,
    /// What no deal accounts for yet.
    left: Decimal,
    ticket: Option<u64>,
    /// The deals counted: the bridge may send one twice.
    deals: BTreeSet<u64>,
    /// Some of it was filled.
    took: bool,
    /// The last state listed its order as working.
    listed: bool,
    /// Its order ended filled: the bridge may have sent less than was asked.
    filled: bool,
    /// Its order ended in the last state read, whose position may be from
    /// before its last fill: the next one's is not.
    ended: bool,
    /// Sent or answered while its account's deals were not read. Kept until
    /// they are, settled or not: only then is its result counted.
    unread: bool,
    /// The position it closes and its price, if that was read.
    entry: Option<(u64, Decimal)>,
    /// The orders of deals without a name that the first read took as history:
    /// one may be its. Its answer says.
    maybe_its: BTreeSet<u64>,
    /// Its result may not be counted, and the trader heard it.
    uncounted: bool,
    told: bool,
}

impl SentClose {
    /// Whether it stands for the asset `here`: sent there, or sent before any
    /// mode was read, under any mode of its login and server.
    pub(super) fn stands(&self, here: &Option<AssetKey>) -> bool {
        let pair = self.of.as_ref().zip(here.as_ref());
        self.of == *here
            || self.any_mode
                && pair.is_some_and(|(of, here)| (of.0, &of.1, &of.3) == (here.0, &here.1, &here.3))
    }

    pub(super) fn count(&mut self, deal: u64, quantity: Decimal) {
        if self.deals.insert(deal) {
            self.left = self.left.saturating_sub(quantity);
            self.took = true;
        }
    }

    /// The side of a close of all of it is not known for sure.
    fn takes_off(&self, open: &Position) -> bool {
        self.side != open.side || is_whole(self.left)
    }
}

impl BrokerCore {
    /// Whether the unanswered close `number` of `of` stands for `here`.
    pub(super) fn close_stands(
        &self,
        number: u64,
        of: &Option<AssetKey>,
        here: &Option<AssetKey>,
    ) -> bool {
        of == here || (self.closes.get(&number)).is_some_and(|sent| sent.stands(here))
    }

    /// The next request is a close.
    pub(super) fn note_close(
        &mut self,
        position: u64,
        side: Side,
        volume: Decimal,
        of: Option<AssetKey>,
    ) {
        let price = self.recon.held.get(&position);
        let unread = |account: &AccountFacts| account.trade_mode == TradeMode::Unknown;
        let sent = SentClose {
            any_mode: self.known_account.as_ref().is_some_and(unread),
            of,
            side,
            left: volume,
            ticket: None,
            deals: BTreeSet::new(),
            took: false,
            listed: false,
            filled: false,
            ended: false,
            unread: !self.is_read(),
            entry: price.map(|price| (position, *price)),
            maybe_its: BTreeSet::new(),
            uncounted: false,
            told: false,
        };
        self.closes.insert(self.next_request, sent);
        self.exit_carried();
    }

    /// The closes of this asset and account that may fill unseen.
    pub(super) fn unclear(&self) -> impl Iterator<Item = u64> + '_ {
        let here = self.view_key();
        (self.closes.iter())
            .filter(move |(number, sent)| {
                let followed = sent.ended || self.is_working(**number, sent);
                sent.stands(&here) && sent.left > Decimal::ZERO && !followed
            })
            .map(|(number, _)| *number)
    }

    /// Whether the broker accepted close `number` and it was not seen to end.
    fn is_working(&self, number: u64, sent: &SentClose) -> bool {
        let ticket = sent.ticket.as_ref();
        sent.listed
            || ticket.is_some_and(|ticket| self.closing.contains_key(ticket))
            || (self.loose.unticketed.iter()).any(|(of, ..)| *of == number)
    }

    /// See [`quantick_trading::TradingVenue::closing`]. A close counts by its
    /// record, less what its deals took, while its answer is waited for or its
    /// order works; an unclear one does not. What deals took that a position
    /// half read still shows counts too.
    #[must_use]
    pub fn closing(&self) -> Decimal {
        let Some(open) = self.book.position() else {
            return Decimal::ZERO;
        };
        if self.exit_waits() {
            return open.quantity;
        }
        let unseen = match open.side {
            Side::Buy => self.torn_by,
            Side::Sell => -self.torn_by,
        };
        let unseen = if self.torn { unseen } else { Decimal::ZERO };
        let here = self.view_key();
        (self.closes.iter())
            .filter(|(number, sent)| {
                sent.stands(&here)
                    // A filled one may have its last deal still to be read.
                    && (!sent.ended || sent.filled)
                    && sent.takes_off(open)
                    && (self.requests.contains_key(number) || self.is_working(**number, sent))
            })
            .fold(unseen.max(Decimal::ZERO), |sum, (_, sent)| {
                sum.saturating_add(sent.left)
            })
            .min(open.quantity)
    }

    /// See [`quantick_trading::BrokerVenue::unclear_closes`].
    #[must_use]
    pub fn unclear_closes(&self) -> Vec<String> {
        self.unclear()
            .map(|number| self.request_id(number))
            .collect()
    }

    /// What no close on its way covers of `open`. The requests `beside` cover
    /// nothing. A close is counted by its record, less what its deals took.
    fn uncovered(&self, open: &Position, beside: &[u64]) -> Decimal {
        let here = self.view_key();
        (self.closes.iter())
            .filter(|(number, sent)| {
                sent.stands(&here) && sent.takes_off(open) && !beside.contains(number)
            })
            .fold(self.surely_held(open), |left, (_, sent)| {
                left.saturating_sub(sent.left)
            })
    }

    /// See [`quantick_trading::BrokerVenue::flatten_by_hand`].
    pub fn flatten_by_hand(&mut self, hand: &TradeOrigin, beside: &[String]) -> Vec<VenueEvent> {
        if let Some(sentence) = self.write_block() {
            return Self::blocked(sentence);
        }
        let unclear: Vec<u64> = self.unclear().collect();
        if unclear.is_empty() || !self.may_be_open() {
            // Beside an exit that waits for another, it stays that one's.
            let by_hand = self.is_a_hands();
            let waits_for = self.waits_for(hand);
            let events = self.flatten();
            if let Some(exit) = &mut self.exit {
                (exit.by_hand, exit.hand) = (by_hand, Some(waits_for));
                exit.unclear = !unclear.is_empty();
                exit.over = None;
            }
            return events;
        }
        let beside: Vec<u64> = (unclear.iter().copied())
            .filter(|number| beside.contains(&self.request_id(*number)))
            .collect();
        let all_answered = beside.len() == unclear.len();
        let (Some(open), Some(ticket)) = (self.book.position().cloned(), self.position_ticket)
        else {
            // With no size to go by, anything still followed is in the way.
            let followed = |sent: &Unsettled| sent.request.is_none_or(|of| !beside.contains(&of));
            if !all_answered {
                return self.only_warn(hand);
            } else if let Some(sent) = self.unsettled().find(followed) {
                return Self::blocked(if sent.is_order() {
                    ORDER_CROSSES
                } else {
                    CLOSE_PENDING
                });
            }
            self.answered_again(hand);
            let mut events = self.close_whatever_is_open();
            events.push(VenueEvent::Notice(VenueNotice::SecondClose));
            return events;
        };
        let closing = self.uncovered(&open, &beside);
        let doubted = beside.is_empty() && self.size_in_doubt();
        if closing <= Decimal::ZERO || doubted {
            return if all_answered {
                Self::blocked(CLOSE_PENDING)
            } else {
                self.only_warn(hand)
            };
        }
        if beside.is_empty() {
            return self.close_uncovered(hand, &open, ticket, closing, unclear);
        }
        // Sized before the cancels: they reach the terminal first.
        let free = closing.saturating_sub(self.orders_against(&open));
        if free <= Decimal::ZERO {
            return Self::blocked(ORDER_CROSSES);
        }
        self.answered_again(hand);
        self.send_close(ticket, open.side.opposite(), free);
        let mut events = self.say_if_changing();
        events.push(VenueEvent::Notice(VenueNotice::SecondClose));
        events
    }

    /// See [`quantick_trading::BrokerVenue::close_by_hand`].
    pub fn close_by_hand(
        &mut self,
        hand: &TradeOrigin,
        amount: CloseAmount,
        beside: &[String],
        warning: &'static str,
    ) -> Vec<VenueEvent> {
        let unclear: Vec<u64> = self.unclear().collect();
        let nothing = matches!(amount, CloseAmount::Partial(part) if part <= Decimal::ZERO);
        let (Some(open), Some(ticket)) = (self.book.position().cloned(), self.position_ticket)
        else {
            return self.close_waiting(hand, amount);
        };
        if unclear.is_empty() || nothing || self.write_block().is_some() {
            return self.close_waiting(hand, amount);
        }
        if let Some(exit) = self.hold_waiting_exit(hand) {
            exit.over = None;
        }
        let closing = self.uncovered(&open, &unclear);
        let free = closing.saturating_sub(self.orders_against(&open));
        if free <= Decimal::ZERO {
            let covered = closing <= Decimal::ZERO && !self.torn;
            return Self::blocked(if covered {
                CLOSE_PENDING
            } else {
                PRESS_AFTER_ORDER
            });
        }
        if self.warns(beside) {
            return Self::blocked(warning);
        }
        let volume = match amount {
            CloseAmount::All => free,
            CloseAmount::Partial(part) => part.min(free),
        };
        self.send_close(ticket, open.side.opposite(), volume);
        let mut events = self.say_if_changing();
        events.push(VenueEvent::Notice(VenueNotice::SecondClose));
        events
    }

    /// A Close beside nothing unclear. What it leaves waiting never goes out
    /// over a close that is unclear by then.
    fn close_waiting(&mut self, hand: &TradeOrigin, amount: CloseAmount) -> Vec<VenueEvent> {
        let (hands, waits_for) = (self.is_a_hands(), self.waits_for(hand));
        let events = self.close(amount);
        if let Some(exit) = self.exit.as_mut().filter(|_| hands) {
            (exit.by_hand, exit.hand) = (true, Some(waits_for));
        }
        events
    }

    /// See [`quantick_trading::BrokerVenue::reverse_by_hand`].
    pub fn reverse_by_hand(
        &mut self,
        intent: OrderIntent,
        beside: &[String],
        warning: &'static str,
    ) -> Vec<VenueEvent> {
        if self.submit_refusal(&intent).is_none() && self.warns(beside) {
            return Self::blocked(warning);
        }
        let unclear = self.unclear().next().is_some();
        let mut events = self.submit(intent);
        let refused = |event: &VenueEvent| matches!(event, VenueEvent::Rejected(_));
        if unclear && !events.iter().any(refused) {
            events.push(VenueEvent::Notice(VenueNotice::ReversedBeside));
        }
        events
    }

    /// See [`quantick_trading::BrokerVenue::others_in_flight`].
    #[must_use]
    pub fn others_in_flight(&self) -> usize {
        let unclear: BTreeSet<u64> = self.unclear().collect();
        let asked = |sent: &Unsettled| sent.request.is_some_and(|of| unclear.contains(&of));
        let asked = self.unsettled().filter(asked).count();
        self.in_flight().saturating_sub(asked)
    }

    /// Whether a close not in `beside` is unclear.
    fn warns(&self, beside: &[String]) -> bool {
        self.unclear()
            .any(|number| !beside.contains(&self.request_id(number)))
    }

    /// Nothing goes out, and a Close that waits does not send it either.
    fn only_warn(&mut self, hand: &TradeOrigin) -> Vec<VenueEvent> {
        self.hold_waiting_exit(hand);
        Self::blocked(UNCLEAR_CLOSE)
    }

    /// The waiting exit that `hand` may end is dropped, aloud, when it would go
    /// out: a hand presses again for it.
    fn hold_waiting_exit(&mut self, hand: &TradeOrigin) -> Option<&mut WaitingExit> {
        let hands = self.is_a_hands();
        let exit = self.exit.as_mut().filter(|exit| {
            let its = exit.hand.as_ref().is_none_or(|of| of == hand);
            hands && (its || *hand == TradeOrigin::Trader)
        })?;
        (exit.by_hand, exit.unclear) = (true, true);
        Some(exit)
    }

    /// Whose the exit is that a press of `hand` leaves waiting: the first
    /// one's, unless the trader presses.
    fn waits_for(&self, hand: &TradeOrigin) -> TradeOrigin {
        let first = self.exit.as_ref().and_then(|exit| exit.hand.as_ref());
        let first = first.filter(|_| *hand != TradeOrigin::Trader);
        first.unwrap_or(hand).clone()
    }

    /// The first press: close what no close covers, at once but for what an
    /// order may still take. That part alone waits for the order.
    fn close_uncovered(
        &mut self,
        hand: &TradeOrigin,
        open: &Position,
        ticket: u64,
        closing: Decimal,
        unclear: Vec<u64>,
    ) -> Vec<VenueEvent> {
        let here = self.view_key();
        let sent_before = (self.closes.iter())
            .filter(|(_, sent)| sent.stands(&here) && sent.takes_off(open))
            .map(|(number, _)| *number)
            .collect();
        // Before it is sized: a target may fill before its cancel.
        self.cancel_resting();
        let free = closing.saturating_sub(self.orders_against(open));
        let free = free.max(Decimal::ZERO);
        if !free.is_zero() {
            self.send_close(ticket, open.side.opposite(), free);
        }
        let orders = self.unsettled().any(|sent| sent.is_order());
        let waits = self.torn || orders || self.reads_once_more();
        let anothers = self.waits_for(hand) != *hand;
        if let Some(exit) = self.exit.as_mut().filter(|_| anothers) {
            // It closes the rest as its own hand was told.
            exit.sent = exit.sent.saturating_add(free);
        } else if self.is_a_hands() && (waits || self.exit_waits()) {
            // The lock's waiting exit stays the lock's.
            let sent = self.exit.as_ref().map_or(Decimal::ZERO, |exit| exit.sent);
            let sent = sent.saturating_add(free);
            let mut exit = WaitingExit::pressed_at(self.silence.clock, sent);
            (exit.by_hand, exit.unclear) = (true, true);
            exit.hand = Some(hand.clone());
            exit.over = Some(Over {
                side: open.side,
                closes: sent_before,
                unfilled: Decimal::ZERO,
            });
            self.exit = Some(exit);
            self.exit_takes_orders();
        }
        let covers = (unclear.iter())
            .filter_map(|number| self.closes.get(number))
            .filter(|sent| sent.takes_off(open))
            .fold(Decimal::ZERO, |sum, sent| sum.saturating_add(sent.left));
        let covered = covers.min(self.surely_held(open).saturating_sub(closing));
        let mut events = self.say_if_changing();
        events.push(VenueEvent::Notice(VenueNotice::ClosedBeside {
            closing,
            covered,
        }));
        events
    }

    /// What the orders on their way may take off `open`.
    fn orders_against(&self, open: &Position) -> Decimal {
        (self.unsettled())
            .chain(self.loose.just_cancelled.iter().copied())
            .filter(|sent| sent.is_order() && sent.side != open.side)
            .fold(Decimal::ZERO, |sum, sent| sum.saturating_add(sent.left))
    }

    /// Whether an order nobody knows the fate of may take any of the position,
    /// or the one shown may be behind the deals read, or what the closes cover
    /// is a guess.
    fn size_in_doubt(&self) -> bool {
        self.in_doubt().next().is_some()
            || self.nameless
            || self.deals.reread.is_some()
            || self.deals.relisted
            || (self.torn_since.is_some() && !self.torn)
    }

    /// Whether an order or a close ended since the position was read: its last
    /// fill may be missing there.
    pub(super) fn reads_once_more(&self) -> bool {
        let here = self.view_key();
        let ended = |sent: &SentClose| sent.ended && sent.stands(&here);
        !self.loose.just_cancelled.is_empty() || self.closes.values().any(ended)
    }

    /// A second press is on its way: nothing of the first one follows it.
    fn answered_again(&mut self, hand: &TradeOrigin) {
        if let Some(exit) = self.hold_waiting_exit(hand) {
            exit.over = None;
        }
        self.cancel_resting();
    }

    /// Send the rest of a flatten pressed `over` unclear closes, less their
    /// share, filled or not. `false` if the position turned, or something may
    /// still take of it: nothing is sent.
    pub(super) fn finish_over(&mut self, over: &Over) -> bool {
        let (Some(open), Some(ticket)) = (self.book.position().cloned(), self.position_ticket)
        else {
            return false;
        };
        // A cancel the broker refused or never answered leaves its order.
        let rests = (self.working.iter()).any(|order| order.side != open.side);
        if open.side != over.side || rests || self.size_in_doubt() {
            return false;
        }
        let held = self.uncovered(&open, &[]);
        if held < Decimal::ZERO {
            // The closes cover more than is open: a fill is not told apart.
            return false;
        }
        let rest = held.saturating_sub(over.unfilled);
        if rest > Decimal::ZERO {
            self.send_close(ticket, open.side.opposite(), rest);
        }
        true
    }

    /// Close `number` is over with `left` of it not filled.
    fn ended_unfilled(&mut self, number: u64, left: Decimal) {
        let over = self.exit.as_mut().and_then(|exit| exit.over.as_mut());
        if let Some(over) = over.filter(|over| over.closes.contains(&number)) {
            over.unfilled = over.unfilled.saturating_add(left);
        }
    }

    /// The close sent here that `deal` names or is of the order of.
    pub(super) fn sent_close(&self, deal: &DealLine) -> Option<u64> {
        let (here, named) = (self.view_key(), self.named_by(deal));
        (self.closes.iter())
            .filter(|(_, sent)| sent.stands(&here))
            .find(|(number, sent)| named == Some(**number) || sent.ticket == Some(deal.order))
            .map(|(number, _)| *number)
    }

    /// Whether a close was sent here, and not refused, since the deals were
    /// last read. `known` are the tickets of all accepted by then.
    pub(super) fn close_unread_since(&self, known: &BTreeSet<u64>) -> bool {
        let here = self.view_key();
        !self.close_tickets.is_subset(known)
            || (self.closes.values()).any(|sent| sent.unread && sent.stands(&here))
    }

    /// Of the first `deals` read here, those of a close sent before: the rest
    /// is history. Marks the closes whose result they do not surely say.
    pub(super) fn unread_deals<'a>(&mut self, deals: &'a [DealLine]) -> Vec<&'a DealLine> {
        let here = self.view_key();
        let closed = (self.closes.values())
            .filter(|sent| sent.stands(&here))
            .filter_map(|sent| Some(sent.entry?.0));
        let held: BTreeSet<u64> = self.recon.held.keys().copied().chain(closed).collect();
        let own: Vec<_> = (deals.iter())
            .filter_map(|deal| Some((self.sent_close(deal)?, deal)))
            .collect();
        let nameless = deals.iter().filter(|deal| {
            deal.reason == "expert"
                && deal.entry != "in"
                && deal.magic == self.config.magic
                && self.named_by(deal).is_none()
                && !self.is_sent_close(deal)
                && (held.is_empty() || held.contains(&deal.position_id))
        });
        let nameless: BTreeSet<u64> = nameless.map(|deal| deal.order).collect();
        let priced = |deal: &DealLine| {
            held.contains(&deal.position_id)
                && (wire::decimal(&deal.price).and(wire::decimal(&deal.volume))).is_some()
        };
        for (number, sent) in &mut self.closes {
            if !sent.stands(&here) {
                continue;
            }
            let mut its = (own.iter())
                .filter(|(of, _)| of == number)
                .map(|(_, deal)| deal)
                .peekable();
            if its.peek().is_some() {
                sent.uncounted |= !its.all(|deal| priced(deal));
            } else if sent.took {
                sent.uncounted = true;
            } else if sent.ticket.is_none() {
                sent.maybe_its.clone_from(&nameless);
            }
        }
        own.into_iter().map(|(_, deal)| deal).collect()
    }

    /// The entry price of the position `deal` closes, as last seen. One left
    /// since is known by its close alone, for the deals of that close: an older
    /// deal of it is history.
    pub(super) fn entry_price(&self, deal: &DealLine) -> Option<Decimal> {
        let held = self.recon.held.get(&deal.position_id).copied();
        held.or_else(|| {
            let sent = self.closes.get(&self.sent_close(deal)?)?;
            let (position, price) = sent.entry?;
            (position == deal.position_id).then_some(price)
        })
    }

    /// The price of the position `deal` closes was never read: mark the close
    /// it was counted for. The event is for an own one no longer kept.
    pub(super) fn note_unpriced(&mut self, deal: &DealLine, own: bool) -> Option<VenueEvent> {
        let known = self.sent_close(deal);
        let mut closes = self.closes.iter_mut();
        let its = closes.find(|(number, sent)| {
            known.map_or(sent.deals.contains(&deal.ticket), |known| known == **number)
        });
        let Some((_, sent)) = its else {
            return own.then_some(NOT_COUNTED);
        };
        sent.uncounted = true;
        None
    }

    /// The deals here are read: every close still followed has its own to come.
    pub(super) fn closes_read(&mut self) {
        let here = self.view_key();
        for sent in self.closes.values_mut().filter(|sent| sent.of == here) {
            sent.unread = false;
        }
    }

    /// Say, once a close, that its result may not be counted: at the first
    /// read it was not sure, or its asset or account was left before that and
    /// counts it only if the trader comes back. Not before its answer: a
    /// refused close has no result.
    pub(super) fn say_uncounted(&mut self) -> Option<VenueEvent> {
        let here = self.view_key();
        let mut said = false;
        for (number, sent) in &mut self.closes {
            if self.requests.contains_key(number) {
                continue;
            }
            let kept = (sent.of.as_ref()).is_none_or(|of| self.left.contains_key(of));
            let left = sent.unread && sent.of != here && !kept;
            let maybe_its = std::mem::take(&mut sent.maybe_its);
            let taken_as_old = match sent.ticket {
                Some(ticket) => maybe_its.contains(&ticket),
                None => !maybe_its.is_empty(),
            };
            sent.uncounted |= left || taken_as_old;
            said |= sent.uncounted && !std::mem::replace(&mut sent.told, sent.uncounted);
        }
        said.then_some(NOT_COUNTED)
    }

    pub(super) fn is_sent_close(&self, deal: &DealLine) -> bool {
        self.sent_close(deal).is_some()
    }

    pub(super) fn is_unclear_close(&self, deal: &DealLine) -> bool {
        let sent = self.sent_close(deal);
        sent.is_some() && self.unclear().any(|number| Some(number) == sent)
    }

    /// The bridge answered request `number`, in time or not. Refused or never
    /// received, it is settled; a ticket is what its deals are known by.
    pub(super) fn close_answered(&mut self, number: u64, reply: &Reply) {
        if reply.unknown || !(accepted(reply.retcode) || unsure(reply)) {
            let sent = self.closes.remove(&number);
            if let Some(sent) = &sent {
                self.ended_unfilled(number, sent.left);
            }
            // One a deal was counted for already is still refused.
            let asked = (self.requests.get(&number)).and_then(|sent| match &sent.pending {
                Pending::Close { of, .. } => Some(of.clone()),
                _ => None,
            });
            if let Some(of) = sent.map(|sent| sent.of).or(asked) {
                let close = VenueRequest::Close;
                let said = if reply.unknown {
                    close.not_sent().to_owned()
                } else {
                    refusal(reply, Some(close)).to_string()
                };
                self.keep_unsent(of, said);
            }
            return;
        }
        let read = self.is_read();
        let Some(sent) = self.closes.get_mut(&number) else {
            return;
        };
        sent.unread |= !read;
        if reply.order == 0 {
            return;
        }
        sent.ticket = Some(reply.order);
        // Its deals may have come first, with no name on them.
        let filled = self.recon.filled.get(&reply.order);
        if let Some(filled) = filled.filter(|_| !sent.took) {
            sent.left = sent.left.saturating_sub(*filled).max(Decimal::ZERO);
            sent.took = true;
            self.nameless = true;
        }
        if sent.left <= Decimal::ZERO && !sent.unread && !sent.uncounted {
            self.closes.remove(&number);
        }
    }

    /// Count a deal that carries no name at all: the one close on its side
    /// without a ticket, if there is one and nothing else it could be.
    pub(super) fn count_nameless(&mut self, deal: &DealLine, side: Side, quantity: Decimal) {
        let named = (deal.comment.as_deref()).is_some_and(|name| !name.trim().is_empty());
        if named
            || self.is_sent_close(deal)
            || self.sweeps_here()
            || self.in_doubt().next().is_some()
        {
            return;
        }
        let here = self.view_key();
        let mut may_be = (self.closes.values_mut())
            .filter(|sent| sent.of == here && sent.side == side && sent.ticket.is_none())
            .filter(|sent| sent.left > Decimal::ZERO);
        let (first, second) = (may_be.next(), may_be.next());
        self.nameless |= first.is_some();
        if let (Some(sent), None) = (first, second) {
            sent.count(deal.ticket, quantity);
        }
    }

    /// Settle the closes whose deals or order `state` shows.
    pub(super) fn settle_closes(&mut self, state: &State) {
        if self.account.is_none() {
            return;
        }
        let here = self.view_key();
        let named: Vec<_> = (state.deals.iter())
            .filter_map(|deal| Some((deal, self.named_by(deal), wire::decimal(&deal.volume)?)))
            .collect();
        let working: Vec<_> = (state.orders.iter())
            .filter(|line| line.magic == self.config.magic)
            .map(|line| {
                (
                    line.ticket,
                    (line.comment.as_deref()).and_then(|name| self.request_number(name)),
                )
            })
            .collect();
        let flat = self.position_ticket.is_none();
        let mut unfilled = Vec::new();
        self.closes.retain(|number, sent| {
            if !sent.stands(&here) {
                return true;
            }
            let mut is_its = |ticket: u64, name: Option<u64>| {
                let its = name == Some(*number) || sent.ticket == Some(ticket);
                sent.ticket = sent.ticket.or(its.then_some(ticket));
                its
            };
            let deals: Vec<_> = (named.iter())
                .filter(|(deal, name, _)| is_its(deal.order, *name))
                .collect();
            sent.listed = (working.iter()).any(|(ticket, name)| is_its(*ticket, *name));
            for (deal, _, volume) in deals {
                sent.count(deal.ticket, *volume);
            }
            let mut dead = false;
            for end in &state.closed_orders {
                if sent.ticket == Some(end.ticket) {
                    dead |= DEAD.contains(&end.state.as_str());
                    sent.filled |= end.state == "filled";
                }
            }
            // No fill takes a close of all of it to zero.
            let whole = sent.took && flat && is_whole(sent.left);
            let over = whole || sent.left <= Decimal::ZERO;
            if !over && !sent.ended {
                sent.ended = dead || (sent.took && sent.filled);
                return true;
            }
            if !over && !sent.filled {
                unfilled.push((*number, sent.left));
            }
            (sent.left, sent.ended) = (Decimal::ZERO, false);
            // One said to be uncounted is not said again at its next deal.
            sent.unread || sent.uncounted || !sent.maybe_its.is_empty()
        });
        for (number, left) in unfilled {
            self.ended_unfilled(number, left);
        }
    }
}
