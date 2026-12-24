//! New orders with no clear answer. Each may be live at the broker, so no
//! entry goes to its symbol and account until the bridge shows what became of
//! it, by its ticket or our own comment on it, or the trader acknowledges it.
//! Its absence from a state settles nothing. Only entries ask here: no exit,
//! cancel or halt ever waits for one.

use std::collections::{BTreeMap, BTreeSet};

use quantick_trading::reconcile::{Mismatch, MismatchKind};
use quantick_trading::{LinkState, Order, OrderId, VenueEvent, VenueNotice, VenueRequest};

use super::{BrokerCore, Pending, accepted, apply::refusal, exit::unsure};
use crate::account::AccountFacts;
use crate::wire::{Reply, State};

/// How an order in the terminal's history ended. `unknown` is no ending.
const ENDINGS: [&str; 5] = ["canceled", "expired", "rejected", "partial", "filled"];

/// Kept through a change of symbol or account: the order may still be live.
#[derive(Debug, Default)]
pub(super) struct Doubts {
    /// Every order sent and not ended, as it would be reported in doubt.
    pub(super) sent: BTreeMap<OrderId, Doubt>,
    open: Vec<Doubt>,
    /// The tags of those the trader acknowledged: they hold nothing any more,
    /// but a late deal is still theirs.
    acked: BTreeSet<String>,
}

#[derive(Debug)]
pub(super) struct Doubt {
    account: AccountFacts,
    order: Mismatch,
}

impl Doubt {
    fn is_on(&self, symbol: &str, account: Option<&AccountFacts>) -> bool {
        self.order.symbol == symbol
            && account.is_some_and(|known| known.same_account(&self.account))
    }

    /// Whether the broker's `ticket`, or the `comment` on it, is this order.
    fn is(&self, ticket: u64, comment: Option<&str>) -> bool {
        self.order.ticket == Some(ticket) || comment.is_some_and(|comment| self.is_tagged(comment))
    }

    fn is_tagged(&self, id: &str) -> bool {
        matches!(&self.order.kind, MismatchKind::OrderInDoubt { tag, .. } if tag == id)
    }
}

impl BrokerCore {
    /// Remember `order`, sent as request `tag`, in case its answer is not clear.
    pub(super) fn note_sent(&mut self, order: &Order, tag: String) {
        let Some(account) = self.account.clone() else {
            return;
        };
        let kind = MismatchKind::OrderInDoubt {
            tag,
            side: order.side,
            volume: order.quantity,
            price: order.price,
        };
        let order_line = Mismatch {
            symbol: self.config.symbol.clone(),
            ticket: None,
            kind,
        };
        let doubt = Doubt {
            account,
            order: order_line,
        };
        self.doubts.sent.insert(order.id, doubt);
    }

    /// Nobody knows whether `id` is live. `ticket` is the answer's, 0 when none.
    pub(super) fn doubt_order(&mut self, id: OrderId, ticket: u64) {
        if let Some(mut doubt) = self.doubts.sent.remove(&id) {
            doubt.order.ticket = Some(ticket)
                .filter(|ticket| *ticket != 0)
                .or_else(|| self.ids.ticket(id));
            self.doubts.open.push(doubt);
            self.recon.revision += 1;
        }
    }

    /// The orders in doubt on the symbol and account shown. With the link down
    /// that is also one not answered yet: no answer may ever come.
    pub(super) fn in_doubt(&self) -> impl Iterator<Item = &Mismatch> {
        let down = self.link != LinkState::Up;
        let unanswered = self.unanswered().filter(move |_| down);
        let any = (self.doubts.open.iter()).chain(unanswered.map(|(_, doubt)| doubt));
        any.filter(|doubt| doubt.is_on(&self.config.symbol, self.known_account.as_ref()))
            .map(|doubt| &doubt.order)
    }

    /// The new orders with no answer yet, each with its request.
    fn unanswered(&self) -> impl Iterator<Item = (u64, &Doubt)> {
        (self.requests.iter()).filter_map(|(number, request)| match request.pending {
            Pending::Submit(id) => Some((*number, self.doubts.sent.get(&id)?)),
            _ => None,
        })
    }

    /// The symbol of an order only this venue knows may be live, in doubt or
    /// not answered yet, and its login if that is not the one shown. One the
    /// trader can acknowledge here comes first.
    #[must_use]
    pub fn doubt_on(&self) -> Option<String> {
        if let Some(order) = self.in_doubt().next() {
            return Some(order.symbol.clone());
        }
        let unanswered = self.unanswered().map(|(_, doubt)| doubt);
        let doubt = (self.doubts.open.iter().chain(unanswered)).next()?;
        let symbol = &doubt.order.symbol;
        Some(if doubt.is_on(symbol, self.known_account.as_ref()) {
            symbol.clone()
        } else {
            format!("{symbol} on login {}", doubt.account.login)
        })
    }

    /// Whether `tag` may name order `id`: it does, or its own is not known.
    pub(super) fn may_be_tagged(&self, id: OrderId, tag: &str) -> bool {
        (self.doubts.sent.get(&id)).is_none_or(|sent| sent.is_tagged(tag))
    }

    /// Whether `comment` names an order in doubt, acknowledged or not: its
    /// deal is no other order's.
    pub(super) fn is_doubted(&self, comment: Option<&str>) -> bool {
        comment.is_some_and(|id| {
            self.doubts.acked.contains(id) || self.doubts.open.iter().any(|d| d.is_tagged(id))
        })
    }

    /// The trader checked the terminal himself. Refused only when `revision`
    /// is not what is shown: never for the link, the market or the time.
    pub fn ack_doubts(&mut self, revision: u64) -> Result<(), &'static str> {
        (self.reconcile_report().doubt_ack_block(revision)).map_or(Ok(()), Err)?;
        let (symbol, account) = (&self.config.symbol, self.known_account.as_ref());
        // Nothing more is asked about one whose answer the link lost.
        let lost: Vec<u64> = (self.unanswered())
            .filter(|(_, doubt)| self.link != LinkState::Up && doubt.is_on(symbol, account))
            .map(|(number, _)| number)
            .collect();
        for number in lost {
            if let Some(request) = self.requests.remove(&number) {
                if self.exit_waits() {
                    // It may still fill: the exit waits for it as for any.
                    self.doubt_answer(&request.pending);
                }
                self.abandon(request.pending, &mut Vec::new());
            }
        }
        let (symbol, account) = (&self.config.symbol, self.known_account.as_ref());
        let acked = &mut self.doubts.acked;
        (self.doubts.open).retain(|doubt| {
            let shown = doubt.is_on(symbol, account);
            if let MismatchKind::OrderInDoubt { tag, .. } = &doubt.order.kind
                && shown
            {
                acked.insert(tag.clone());
            }
            !shown
        });
        Ok(())
    }

    /// Settle each doubt whose order `state` shows: working, filled or ended.
    pub(super) fn settle_doubts(&mut self, state: &State) {
        let (symbol, account) = (&self.config.symbol, self.known_account.as_ref());
        let before = self.doubts.open.len();
        let mut working = Vec::new();
        self.doubts.open.retain(|doubt| {
            if !doubt.is_on(symbol, account) {
                return true;
            }
            let listed = (state.orders.iter()).find(|o| doubt.is(o.ticket, o.comment.as_deref()));
            working.extend(listed.map(|order| order.ticket));
            let dealt = (state.deals.iter()).any(|d| doubt.is(d.order, d.comment.as_deref()));
            let ended = (state.closed_orders.iter())
                .any(|c| doubt.is(c.ticket, None) && ENDINGS.contains(&c.state.as_str()));
            listed.is_none() && !dealt && !ended
        });
        // A deal read before the answer to its order: whatever that says, the
        // order is shown.
        for request in self.requests.values() {
            if let Pending::Submit(id) = request.pending
                && let Some(sent) = self.doubts.sent.get(&id)
                && (state.deals.iter()).any(|d| sent.is(d.order, d.comment.as_deref()))
            {
                self.doubts.sent.remove(&id);
            }
        }
        self.recon.revision += u64::from(self.doubts.open.len() != before);
        // It rests after all and was sent from here: no order unknown to the
        // book, which would ask for an acknowledgement of its own.
        for ticket in working {
            if (self.working.iter()).any(|order| self.ids.ticket(order.id) == Some(ticket)) {
                self.ids.adopted.remove(&ticket);
            }
        }
    }

    /// An answer nobody waits for any more. For an order in doubt it still
    /// says that it never went out, or the ticket to know it by.
    pub(super) fn late_answer(&mut self, reply: &Reply) -> Vec<VenueEvent> {
        let id = reply.id.as_deref().unwrap_or_default();
        let Some(at) = (self.doubts.open.iter()).position(|doubt| doubt.is_tagged(id)) else {
            return Vec::new();
        };
        if reply.unknown || !(accepted(reply.retcode) || unsure(reply)) {
            self.doubts.open.remove(at);
            self.recon.revision += 1;
            let request = VenueRequest::Submit;
            return vec![if reply.unknown {
                VenueEvent::Notice(VenueNotice::NotSent { request })
            } else {
                VenueEvent::Rejected(refusal(reply, Some(request)))
            }];
        }
        if reply.order != 0 {
            self.doubts.open[at].order.ticket = Some(reply.order);
            self.recon.revision += 1;
        }
        Vec::new()
    }
}
