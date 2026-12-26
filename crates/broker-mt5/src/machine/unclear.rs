//! The closes sent, each kept by its request until it is settled: by an answer
//! that says it did not go out, by its deals, or by its order's end. One that
//! nothing else here follows is unclear: it may still fill, and beside a second
//! close it would open the other side. Time settles nothing.
//!
//! Only a flatten pressed by hand asks here. The kill switch, the trading
//! lock, Close and Reverse do not.

use std::collections::BTreeSet;

use quantick_engine::Side;
use quantick_trading::broker::UNCLEAR_CLOSE;
use quantick_trading::{VenueEvent, VenueNotice};
use rust_decimal::Decimal;

use super::exit::{Unsettled, is_whole, unsure};
use super::left::AssetKey;
use super::{BrokerCore, CLOSE_PENDING, ORDER_CROSSES, accepted};
use crate::wire::{self, DealLine, Reply, State};

/// How a close's order ends with nothing more to fill. `filled` waits for one
/// of its deals.
const DEAD: [&str; 4] = ["canceled", "expired", "rejected", "partial"];

#[derive(Debug)]
pub(super) struct SentClose {
    of: Option<AssetKey>,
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
}

impl SentClose {
    pub(super) fn count(&mut self, deal: u64, quantity: Decimal) {
        if self.deals.insert(deal) {
            self.left = self.left.saturating_sub(quantity);
            self.took = true;
        }
    }
}

impl BrokerCore {
    /// The next request is a close.
    pub(super) fn note_close(&mut self, side: Side, volume: Decimal, of: Option<AssetKey>) {
        let sent = SentClose {
            of,
            side,
            left: volume,
            ticket: None,
            deals: BTreeSet::new(),
            took: false,
            listed: false,
            filled: false,
        };
        self.closes.insert(self.next_request, sent);
    }

    /// The closes of this asset and account that may fill unseen.
    pub(super) fn unclear(&self) -> impl Iterator<Item = u64> + '_ {
        let here = self.view_key();
        let followed = |number: u64, sent: &SentClose| {
            let ticket = sent.ticket.as_ref();
            sent.listed
                || ticket.is_some_and(|ticket| self.closing.contains_key(ticket))
                || (self.loose.unticketed.iter()).any(|(of, ..)| *of == number)
        };
        (self.closes.iter())
            .filter(move |(number, sent)| sent.of == here && !followed(**number, sent))
            .map(|(number, _)| *number)
    }

    /// See [`quantick_trading::BrokerVenue::unclear_closes`].
    #[must_use]
    pub fn unclear_closes(&self) -> Vec<String> {
        self.unclear()
            .map(|number| self.request_id(number))
            .collect()
    }

    /// See [`quantick_trading::BrokerVenue::flatten_by_hand`].
    pub fn flatten_by_hand(&mut self, again: bool) -> Vec<VenueEvent> {
        if let Some(sentence) = self.write_block() {
            return Self::blocked(sentence);
        }
        let unclear: Vec<u64> = self.unclear().collect();
        if unclear.is_empty() || !self.may_be_open() {
            // Beside an exit that waits for another, it stays that one's.
            let by_hand = self.exit.as_ref().is_none_or(|exit| exit.by_hand);
            let events = self.flatten();
            if let Some(exit) = &mut self.exit {
                exit.by_hand = by_hand;
                exit.unclear |= !unclear.is_empty();
            }
            return events;
        }
        if !again {
            return Self::blocked(UNCLEAR_CLOSE);
        }
        // Sized before the cancels: they reach the terminal first.
        let sized = match (self.book.position(), self.position_ticket) {
            (Some(open), Some(ticket)) => {
                let free = self.free_beside(open, &unclear);
                Some((ticket, open.side.opposite(), free))
            }
            _ => None,
        };
        // With no size to go by, anything still followed is in the way.
        let followed = |sent: &Unsettled| sent.request.is_none_or(|of| !unclear.contains(&of));
        let held = match sized {
            Some((.., free)) => free <= Decimal::ZERO,
            None => self.unsettled().any(|sent| followed(&sent)),
        };
        if held {
            let order = (self.unsettled()).any(|sent| !sent.close && sent.request.is_none());
            return Self::blocked(if order { ORDER_CROSSES } else { CLOSE_PENDING });
        }
        if let Some(exit) = &mut self.exit {
            exit.unclear = true;
        }
        self.cancel_resting();
        let mut events = match sized {
            Some((ticket, side, volume)) => {
                self.send_close(ticket, side, volume);
                self.say_if_changing()
            }
            None => self.close_whatever_is_open(),
        };
        events.push(VenueEvent::Notice(VenueNotice::SecondClose));
        events
    }

    /// The close sent here that `deal` names or is of the order of.
    fn sent_close(&self, deal: &DealLine) -> Option<u64> {
        let named = self.named_by(deal);
        (self.closes.iter())
            .find(|(number, sent)| named == Some(**number) || sent.ticket == Some(deal.order))
            .map(|(number, _)| *number)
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
            self.closes.remove(&number);
            return;
        }
        let Some(sent) = self.closes.get_mut(&number).filter(|_| reply.order != 0) else {
            return;
        };
        sent.ticket = Some(reply.order);
        // Its deals may have come first, with no name on them.
        let filled = self.recon.filled.get(&reply.order);
        if let Some(filled) = filled.filter(|_| !sent.took) {
            sent.left = sent.left.saturating_sub(*filled);
            sent.took = true;
        }
        if sent.left <= Decimal::ZERO {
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
            .filter(|sent| sent.of == here && sent.side == side && sent.ticket.is_none());
        if let (Some(sent), None) = (may_be.next(), may_be.next()) {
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
        self.closes.retain(|number, sent| {
            if sent.of != here {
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
            let over = sent.took && (sent.filled || (flat && is_whole(sent.left)));
            !dead && !over && sent.left > Decimal::ZERO
        });
    }
}
