//! What the terminal says of new orders with no clear answer, read into the
//! ledger every broker venue shares ([`quantick_trading::doubt`]).

use quantick_trading::doubt::{Seen, View};
use quantick_trading::reconcile::Mismatch;
use quantick_trading::{
    AccountFacts, LinkState, Order, OrderId, VenueEvent, VenueNotice, VenueRequest,
};

use super::{BrokerConfig, BrokerCore, Pending, accepted, apply::refusal, exit::unsure};
use crate::wire::{Reply, State};

/// How an order in the terminal's history ended. `unknown` is no ending.
const ENDINGS: [&str; 5] = ["canceled", "expired", "rejected", "partial", "filled"];

/// Of its parts, so that the ledger beside them can change.
fn view<'a>(
    config: &'a BrokerConfig,
    account: Option<&'a AccountFacts>,
    link: LinkState,
) -> View<'a> {
    View {
        symbol: &config.symbol,
        account,
        link,
    }
}

impl BrokerCore {
    /// Remember `order`, sent as request `tag`, in case its answer is not clear.
    pub(super) fn note_sent(&mut self, order: &Order, tag: String) {
        if let Some(account) = self.account.clone() {
            let symbol = &self.config.symbol;
            self.doubts.note_sent(order, tag, symbol, account);
        }
    }

    /// Nobody knows whether `id` is live. `ticket` is the answer's, 0 when none.
    pub(super) fn doubt_order(&mut self, id: OrderId, ticket: u64) {
        let ticket = Some(ticket).filter(|ticket| *ticket != 0);
        let ticket = ticket.or_else(|| self.ids.ticket(id));
        self.recon.revision += u64::from(self.doubts.doubt(id, ticket));
    }

    fn view(&self) -> View<'_> {
        view(&self.config, self.known_account.as_ref(), self.link)
    }

    /// The new orders with no answer yet.
    fn waiting(&self) -> impl Iterator<Item = OrderId> + Clone {
        (self.requests.values()).filter_map(|request| match request.pending {
            Pending::Submit(id) => Some(id),
            _ => None,
        })
    }

    pub(super) fn in_doubt(&self) -> impl Iterator<Item = &Mismatch> {
        self.doubts.in_doubt(self.view(), self.waiting())
    }

    /// See [`quantick_trading::BrokerVenue::doubt_on`].
    #[must_use]
    pub fn doubt_on(&self) -> Option<String> {
        self.doubts.doubt_on(self.view(), self.waiting())
    }

    /// The trader checked the terminal himself. Refused only when `revision`
    /// is not what is shown: never for the link, the market or the time.
    pub fn ack_doubts(&mut self, revision: u64) -> Result<(), &'static str> {
        (self.reconcile_report().doubt_ack_block(revision)).map_or(Ok(()), Err)?;
        // Nothing more is asked about one whose answer the link lost.
        let lost: Vec<u64> = (self.requests.iter())
            .filter(|(_, request)| {
                matches!(request.pending, Pending::Submit(id) if self.doubts.is_lost(id, self.view()))
            })
            .map(|(number, _)| *number)
            .collect();
        for number in lost {
            if let Some(request) = self.requests.remove(&number) {
                if self.exit_waits() {
                    // It may still fill: the exit waits for it as for any.
                    self.doubt_answer(number, &request.pending);
                }
                self.abandon(request.pending, &mut Vec::new());
            }
        }
        let view = view(&self.config, self.known_account.as_ref(), self.link);
        self.doubts.acknowledge(view);
        Ok(())
    }

    /// Settle each doubt whose order `state` shows: working, filled or ended.
    pub(super) fn settle_doubts(&mut self, state: &State) {
        let seen = |ticket, tag| Seen { ticket, tag };
        let working = (state.orders.iter()).map(|o| seen(o.ticket, o.comment.as_deref()));
        let deals: Vec<_> = (state.deals.iter())
            .map(|deal| seen(deal.order, deal.comment.as_deref()))
            .collect();
        let ended = (state.closed_orders.iter())
            .filter(|closed| ENDINGS.contains(&closed.state.as_str()))
            .map(|closed| seen(closed.ticket, None));
        let shown: Vec<_> = working
            .clone()
            .chain(deals.iter().copied())
            .chain(ended)
            .collect();
        let view = view(&self.config, self.known_account.as_ref(), self.link);
        let settled = self.doubts.settle(view, &shown);
        let waiting: Vec<_> = self.waiting().collect();
        self.doubts.settle_waiting(waiting.into_iter(), &deals);
        self.recon.revision += u64::from(!settled.is_empty());
        // It rests after all and was sent from here: no order unknown to the
        // book, which would ask for an acknowledgement of its own.
        for doubt in settled {
            if let Some(Seen { ticket, .. }) = working.clone().find(|order| doubt.is(*order))
                && (self.working.iter()).any(|order| self.ids.ticket(order.id) == Some(ticket))
            {
                self.ids.adopted.remove(&ticket);
            }
        }
    }

    /// An answer nobody waits for any more. For an order in doubt it still
    /// says that it never went out, or the ticket to know it by.
    pub(super) fn late_answer(&mut self, reply: &Reply) -> Vec<VenueEvent> {
        let id = reply.id.as_deref().unwrap_or_default();
        if reply.unknown || !(accepted(reply.retcode) || unsure(reply)) {
            if !self.doubts.never_sent(id) {
                return Vec::new();
            }
            self.recon.revision += 1;
            let request = VenueRequest::Submit;
            return vec![if reply.unknown {
                VenueEvent::Notice(VenueNotice::NotSent { request })
            } else {
                VenueEvent::Rejected(refusal(reply, Some(request)))
            }];
        }
        let named = reply.order != 0 && self.doubts.name_ticket(id, reply.order);
        self.recon.revision += u64::from(named);
        Vec::new()
    }
}
