//! An exit whose position the terminal does not list, with no deal that took it
//! off ([`super::proof`]). It ends once the deals show that the position closed,
//! or goes out once that same position is listed again: the same ticket and side,
//! never more than was open at the press.
//!
//! An exit that was refused or ended unsent stands in the reconcile report until
//! the trader acknowledges it or presses again.

use quantick_trading::reconcile::{Mismatch, MismatchKind};
use quantick_trading::{VenueEvent, VenueNotice};
use rust_decimal::Decimal;

use super::BrokerCore;
use super::left::AssetKey;
use super::proof::Proof;

/// How many reads without the position before the trader is told: the deal of a
/// real close may come a read or two late.
const TELL_AFTER: u8 = 3;

/// The position an exit is for: what was open at its press, and what became of it.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Bound {
    ticket: Option<u64>,
    /// Bought positive.
    pub(super) net: Decimal,
    /// What of it was listed before its deal: that one changes nothing here.
    ahead: Decimal,
}

impl Bound {
    /// One more deal. An `own` order was sent before the press and counts in
    /// full. A close only takes off, and what a hand opens or adds came later.
    fn deal(&mut self, mut signed: Decimal, order: u64, own: bool) {
        if (self.ahead * signed) > Decimal::ZERO {
            let known = if signed.abs() < self.ahead.abs() {
                signed
            } else {
                self.ahead
            };
            self.ahead -= known;
            signed -= known;
        }
        if signed.is_zero() {
            return;
        }
        let net = self.net + signed;
        let against = (self.net * signed).is_sign_negative();
        if own {
            if self.net.is_zero() || (self.net * net).is_sign_negative() {
                self.ticket = Some(order);
            }
            self.net = net;
        } else if against && signed.abs() >= self.net.abs() {
            self.net = Decimal::ZERO;
        } else if against {
            self.net = net;
        }
    }
}

impl BrokerCore {
    /// The terminal lists no own position, and the deals leave one open.
    pub(super) fn is_unlisted(&self) -> bool {
        self.position_ticket.is_none() && !self.recon.proof.net().is_zero()
    }

    /// What an exit pressed now is for.
    pub(super) fn bound(&self) -> Bound {
        Bound {
            ticket: self.recon.proof.ticket(),
            net: self.recon.proof.net(),
            ahead: self.recon.proof.ahead(),
        }
    }

    /// The waiting exit the trader was told of: his ack ends it.
    pub(super) fn told_exit(&self) -> Option<Mismatch> {
        let exit = self.exit.as_ref()?;
        let told = exit.unlisted_reads >= TELL_AFTER && self.is_unlisted();
        told.then(|| Mismatch {
            symbol: self.config.symbol.clone(),
            ticket: self.recon.proof.ticket(),
            kind: MismatchKind::ExitUnlisted {
                cancels: exit.orders,
            },
        })
    }

    /// Keep that an exit of `of` was not carried out, and why. A flatten
    /// `cancels` the resting orders first.
    pub(super) fn keep_unsent(&mut self, of: Option<AssetKey>, said: String, cancels: bool) {
        self.recon.revision += 1;
        let cancels = cancels || self.exit.as_ref().is_some_and(|exit| exit.orders);
        let (account, symbol) =
            of.map_or((None, self.config.symbol.clone()), |of| (Some(of.0), of.2));
        self.unsent = Some(Mismatch {
            symbol,
            ticket: None,
            kind: MismatchKind::ExitUnsent {
                account,
                said,
                cancels,
            },
        });
    }

    /// The trader acknowledges the exits shown: one that waits ends, and that it
    /// was not sent is said with the next read.
    pub(super) fn ack_exits(&mut self) {
        if self.told_exit().is_some()
            && let Some(VenueEvent::Notice(said)) = self.dropped().pop()
        {
            self.loose.dropped = Some(said);
        }
        self.unsent = None;
        self.recon.revision += 1;
    }

    /// A press of an exit, a flatten if it `cancels`. One that is carried out or
    /// waits takes the place of an exit that was not.
    pub(crate) fn press(
        &mut self,
        cancels: bool,
        act: impl FnOnce(&mut Self) -> Vec<VenueEvent>,
    ) -> Vec<VenueEvent> {
        let events = act(self);
        let refused = |event: &VenueEvent| matches!(event, VenueEvent::Rejected(_));
        if !events.iter().any(refused) {
            let (symbol, login) = (&self.config.symbol, self.view_key().map(|key| key.0));
            let old = self.unsent.take_if(|unsent| {
                let of = matches!(unsent.kind, MismatchKind::ExitUnsent { account, .. } if account == login);
                of && unsent.symbol == *symbol
            });
            self.recon.revision += u64::from(old.is_some());
            // The stops a flatten took off are not back because he presses Close.
            let gone =
                |old: Mismatch| matches!(old.kind, MismatchKind::ExitUnsent { cancels: true, .. });
            self.flattens = cancels || old.is_some_and(gone);
        }
        events
    }

    /// The answer to a press while only the list is waited for.
    pub(super) fn tell_unlisted(&mut self) -> Vec<VenueEvent> {
        let Some(exit) = &mut self.exit else {
            return Vec::new();
        };
        exit.unlisted_reads = TELL_AFTER;
        self.recon.revision += 1;
        vec![VenueEvent::Notice(VenueNotice::ExitUnlisted {
            cancels: exit.orders,
        })]
    }

    fn count_unlisted(&mut self) -> Vec<VenueEvent> {
        match &mut self.exit {
            Some(exit) if exit.unlisted_reads < TELL_AFTER => {
                exit.unlisted_reads += 1;
                if exit.unlisted_reads == TELL_AFTER {
                    self.tell_unlisted()
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    /// With nothing else on its way and the position just read: `None` if the
    /// waiting exit may go out, else what is to be said.
    pub(super) fn wait_for_the_list(&mut self) -> Option<Vec<VenueEvent>> {
        let missing = self.is_unlisted();
        let exit = self.exit.as_mut()?;
        exit.missed |= missing;
        if !exit.missed {
            return None;
        }
        let of = exit.bound;
        if of.net.is_zero() || (self.position_ticket.is_none() && !missing) {
            if !self.recon.proof.net().is_zero() {
                // What is open now came later.
                return Some(self.dropped());
            }
            // The deals show that it closed.
            self.exit = None;
            return Some(Vec::new());
        }
        if missing {
            return Some(self.count_unlisted());
        }
        let short = of.net.is_sign_negative();
        let turned = !self.position_unknown() && self.shown_net().is_sign_negative() != short;
        (self.position_ticket != of.ticket || turned).then(|| self.dropped())
    }

    fn dropped(&mut self) -> Vec<VenueEvent> {
        let mut events = Vec::new();
        self.drop_exit(&mut events);
        events
    }

    /// Prove from `net`, the first list that can be read, on. An empty one takes
    /// nothing from a waiting exit whose position was listed before it.
    pub(super) fn prove_from(&mut self, net: Decimal, ticket: Option<u64>) {
        let kept = (self.recon.proof.net(), self.recon.proof.ticket());
        let keeps = net.is_zero() && self.exit_waits();
        let (net, ticket) = if keeps { kept } else { (net, ticket) };
        self.recon.proof = Proof::first(net, ticket);
    }

    /// One more deal, of an `own` order or not.
    pub(super) fn prove(&mut self, signed: Decimal, order: u64, own: bool) {
        self.recon.proof.deal(signed, order);
        if let Some(exit) = &mut self.exit {
            exit.bound.deal(signed, order, own);
        }
    }
}
