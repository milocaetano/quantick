//! New orders that may be live at the broker with no clear answer: the one
//! rule every broker venue keeps, run by [`crate::conduct`].
//!
//! No entry goes to such an order's symbol and account until the broker shows
//! what became of it, by its ticket or our own tag on it, or the trader
//! acknowledges it. Its absence from a state settles nothing. Only entries
//! ask here: no exit, cancel or halt ever waits for one.
//!
//! The venue owns its requests and reads its broker's words. It says which
//! orders it still waits for, as `waiting`, and moves its reconcile revision
//! whenever a call here says that the list moved.

use std::collections::{BTreeMap, BTreeSet};

use crate::broker::{AccountFacts, LinkState, TradeMode};
use crate::order::{Order, OrderId};
use crate::reconcile::{Mismatch, MismatchKind};

/// Kept through a change of symbol or account: an order may still be live.
#[derive(Debug, Default)]
pub struct DoubtLedger {
    /// Every order sent and not ended, as it would be reported in doubt.
    sent: BTreeMap<OrderId, Doubt>,
    open: Vec<Doubt>,
    /// The tags of those the trader acknowledged: they hold nothing any more,
    /// but a late deal is still theirs.
    acked: BTreeSet<String>,
}

/// What the venue is on now.
#[derive(Debug, Clone, Copy)]
pub struct View<'a> {
    pub symbol: &'a str,
    /// The account last known, also while the link is down.
    pub account: Option<&'a AccountFacts>,
    pub link: LinkState,
}

/// An order as the broker names it: working, filled or ended.
#[derive(Debug, Clone, Copy)]
pub struct Seen<'a> {
    pub ticket: u64,
    pub tag: Option<&'a str>,
}

/// One order as the ledger holds it.
#[derive(Debug)]
pub struct Doubt {
    account: AccountFacts,
    order: Mismatch,
}

impl Doubt {
    fn is_on(&self, symbol: &str, account: Option<&AccountFacts>) -> bool {
        self.order.symbol == symbol
            && account.is_some_and(|known| known.same_account(&self.account))
    }

    /// Whether the broker's ticket, or the tag on it, is this order's.
    #[must_use]
    pub fn is(&self, seen: Seen<'_>) -> bool {
        self.order.ticket == Some(seen.ticket) || seen.tag.is_some_and(|tag| self.is_tagged(tag))
    }

    fn tag(&self) -> Option<&str> {
        match &self.order.kind {
            MismatchKind::OrderInDoubt { tag, .. } => Some(tag),
            _ => None,
        }
    }

    fn is_tagged(&self, tag: &str) -> bool {
        self.tag() == Some(tag)
    }
}

impl DoubtLedger {
    /// The first mode read under the login and server of `facts`: an order
    /// sent there before is that account's.
    pub fn mode_read(&mut self, facts: &AccountFacts) {
        for doubt in self.sent.values_mut().chain(&mut self.open) {
            let of = &mut doubt.account;
            if of.trade_mode == TradeMode::Unknown
                && (of.login, &of.server) == (facts.login, &facts.server)
            {
                of.trade_mode = facts.trade_mode;
            }
        }
    }

    /// Remember `order`, sent to `symbol` on `account` with `tag` as its name
    /// at the broker, in case its answer is not clear.
    pub fn note_sent(&mut self, order: &Order, tag: String, symbol: &str, account: AccountFacts) {
        let kind = MismatchKind::OrderInDoubt {
            tag,
            side: order.side,
            volume: order.quantity,
            price: order.price,
        };
        let order_line = Mismatch {
            symbol: symbol.to_owned(),
            ticket: None,
            kind,
        };
        let doubt = Doubt {
            account,
            order: order_line,
        };
        self.sent.insert(order.id, doubt);
    }

    /// What became of `id` is known: it is not live unseen.
    pub fn end(&mut self, id: OrderId) {
        self.sent.remove(&id);
    }

    /// Nobody knows whether `id`, with that `ticket` if any, is live. Whether
    /// the list moved: an order that ended is not doubted again.
    #[must_use]
    pub fn doubt(&mut self, id: OrderId, ticket: Option<u64>) -> bool {
        let Some(mut doubt) = self.sent.remove(&id) else {
            return false;
        };
        doubt.order.ticket = ticket;
        self.open.push(doubt);
        true
    }

    /// The orders in doubt on the symbol and account shown. With the link down
    /// that is also one not answered yet: no answer may ever come.
    pub fn in_doubt<'a>(
        &'a self,
        view: View<'a>,
        waiting: impl Iterator<Item = OrderId> + 'a,
    ) -> impl Iterator<Item = &'a Mismatch> {
        let open = (self.open.iter()).filter(move |doubt| doubt.is_on(view.symbol, view.account));
        let lost = self.unanswered(waiting.filter(move |id| self.is_lost(*id, view)));
        open.chain(lost).map(|doubt| &doubt.order)
    }

    fn unanswered<'a>(
        &'a self,
        waiting: impl Iterator<Item = OrderId> + 'a,
    ) -> impl Iterator<Item = &'a Doubt> {
        waiting.filter_map(|id| self.sent.get(&id))
    }

    /// The symbol of an order only this venue knows may be live, in doubt or
    /// not answered yet, and its login if that is not the one shown. One the
    /// trader can acknowledge here comes first.
    #[must_use]
    pub fn doubt_on(
        &self,
        view: View<'_>,
        waiting: impl Iterator<Item = OrderId> + Clone,
    ) -> Option<String> {
        if let Some(order) = self.in_doubt(view, waiting.clone()).next() {
            return Some(order.symbol.clone());
        }
        let doubt = (self.open.iter().chain(self.unanswered(waiting))).next()?;
        let symbol = &doubt.order.symbol;
        Some(if doubt.is_on(symbol, view.account) {
            symbol.clone()
        } else {
            format!("{symbol} on login {}", doubt.account.login)
        })
    }

    /// Whether `tag` may name order `id`: it does, or its own is not known.
    #[must_use]
    pub fn may_be_tagged(&self, id: OrderId, tag: &str) -> bool {
        (self.sent.get(&id)).is_none_or(|sent| sent.is_tagged(tag))
    }

    /// Whether `tag` names an order in doubt, acknowledged or not: its deal is
    /// no other order's.
    #[must_use]
    pub fn is_doubted(&self, tag: &str) -> bool {
        self.acked.contains(tag) || self.open.iter().any(|doubt| doubt.is_tagged(tag))
    }

    /// Whether `id`, not answered yet, is among those [`Self::acknowledge`]
    /// frees: the link lost its answer. The venue stops waiting for it and
    /// calls [`Self::doubt`] first.
    #[must_use]
    pub fn is_lost(&self, id: OrderId, view: View<'_>) -> bool {
        view.link != LinkState::Up
            && (self.sent.get(&id)).is_some_and(|doubt| doubt.is_on(view.symbol, view.account))
    }

    /// The trader checked the broker himself for the orders shown. The venue
    /// refuses a list that moved since, by
    /// [`crate::reconcile::ReconcileReport::doubt_ack_block`], and nothing else.
    pub fn acknowledge(&mut self, view: View<'_>) {
        let acked = &mut self.acked;
        self.open.retain(|doubt| {
            let shown = doubt.is_on(view.symbol, view.account);
            if shown {
                acked.extend(doubt.tag().map(str::to_owned));
            }
            !shown
        });
    }

    /// Settle each doubt whose order a state of `view` shows. Those settled:
    /// the list moved if there is any.
    #[must_use]
    pub fn settle(&mut self, view: View<'_>, seen: &[Seen<'_>]) -> Vec<Doubt> {
        let shown = |doubt: &mut Doubt| {
            doubt.is_on(view.symbol, view.account) && seen.iter().any(|seen| doubt.is(*seen))
        };
        self.open.extract_if(.., shown).collect()
    }

    /// A deal read before the answer to its order: whatever that says, the
    /// order is shown.
    pub fn settle_waiting(&mut self, waiting: impl Iterator<Item = OrderId>, deals: &[Seen<'_>]) {
        for id in waiting {
            let is_dealt = |sent: &Doubt| deals.iter().any(|deal| sent.is(*deal));
            if self.sent.get(&id).is_some_and(is_dealt) {
                self.sent.remove(&id);
            }
        }
    }

    /// A late answer says that the order in doubt tagged `tag` never went out.
    /// Whether there was one, so the list moved.
    #[must_use]
    pub fn never_sent(&mut self, tag: &str) -> bool {
        let at = self.open.iter().position(|doubt| doubt.is_tagged(tag));
        at.map(|at| self.open.remove(at)).is_some()
    }

    /// A late answer gives the ticket to know the order in doubt tagged `tag`
    /// by. Whether there was one, so the list moved.
    #[must_use]
    pub fn name_ticket(&mut self, tag: &str, ticket: u64) -> bool {
        let found = self.open.iter_mut().find(|doubt| doubt.is_tagged(tag));
        found
            .map(|doubt| doubt.order.ticket = Some(ticket))
            .is_some()
    }
}
