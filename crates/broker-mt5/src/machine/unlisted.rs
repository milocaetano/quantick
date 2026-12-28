//! An exit whose position the terminal does not list, with no deal that took it
//! off ([`super::proof`]). It ends once the deals show that the position closed,
//! or goes out once that same position is listed again: the same ticket and side,
//! never more than was open at the press.

use quantick_engine::Side;
use quantick_trading::reconcile::{Mismatch, MismatchKind};
use quantick_trading::{VenueEvent, VenueNotice};
use rust_decimal::Decimal;

use super::exit::WaitingExit;
use super::proof::Proof;
use super::{BrokerCore, signed};
use crate::wire::Reply;

/// How many reads without the position, or refusals of its close while listed,
/// before the trader is told: the deal of a real close may come a read or two late.
const TELL_AFTER: u8 = 3;

/// The bridge found no such position: nothing was sent.
const NOT_OPEN: &str = "is not open: nothing to close";

/// The position an exit is for.
#[derive(Debug, Clone, Copy)]
pub(super) struct Unlisted {
    ticket: Option<u64>,
    side: Side,
    /// Open at the press, less what deals took off since it went missing.
    pub(super) left: Decimal,
}

impl Unlisted {
    fn deal(&mut self, side: Side, quantity: Decimal) {
        if side != self.side {
            self.left = self.left.saturating_sub(quantity).max(Decimal::ZERO);
        }
    }
}

/// What may be open at a press.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Reach {
    /// Bought positive.
    least: Decimal,
    most: Decimal,
    /// The position open then: 0 if none was, `None` if not known.
    ticket: Option<u64>,
}

/// The last close of an exit, until the bridge answers it.
#[derive(Debug)]
pub(super) struct LastClose {
    request: u64,
    pub(super) exit: WaitingExit,
    /// The exit had waited for the list, or an earlier close found nothing.
    again: bool,
}

impl BrokerCore {
    /// The terminal lists no own position, and the deals leave one open.
    pub(super) fn is_unlisted(&self) -> bool {
        self.position_ticket.is_none() && !self.recon.proof.net().is_zero()
    }

    /// The least and the most that may be open, bought positive, by what is
    /// known at a press and still on its way.
    pub(super) fn reach(&self) -> Reach {
        let (shown, dealt) = (self.shown_net(), self.recon.proof.net());
        let shown = (self.book.position()).map_or(dealt, |_| shown);
        let (least, most) = self.unsettled().fold(
            (shown.min(dealt), shown.max(dealt)),
            |(least, most), sent| match sent.side {
                Side::Buy => (least, most.saturating_add(sent.left)),
                Side::Sell => (least.saturating_sub(sent.left), most),
            },
        );
        let ticket = if dealt.is_zero() {
            Some(0)
        } else {
            self.recon.proof.ticket()
        };
        Reach {
            least,
            most,
            ticket,
        }
    }

    /// What to say of an exit that waits for a position not listed.
    fn unlisted_notice(exit: &WaitingExit) -> VenueNotice {
        VenueNotice::ExitUnlisted {
            cancels: exit.orders,
        }
    }

    /// The waiting exit the trader was told of, as his ack ends it.
    pub(super) fn told_exit(&self) -> Option<Mismatch> {
        let exit = self.exit.as_ref()?;
        let told = exit.unlisted.is_some() && exit.unlisted_reads >= TELL_AFTER;
        (told && self.is_unlisted()).then(|| Mismatch {
            symbol: self.config.symbol.clone(),
            ticket: self.recon.proof.ticket(),
            kind: MismatchKind::ExitUnlisted {
                cancels: exit.orders,
            },
        })
    }

    /// The trader accepts that nothing is listed. That the exit was not sent is
    /// said with the next read.
    pub(super) fn give_up_exit(&mut self) {
        self.recon.revision += 1;
        if let Some(VenueEvent::Notice(said)) = self.dropped().pop() {
            self.loose.dropped = Some(said);
        }
    }

    /// What a press now is for, if a close of an earlier press waits or is on its
    /// way because the app sends it again: only what is open now.
    pub(super) fn bound_press(&self) -> Option<Unlisted> {
        let bound = |exit: &WaitingExit| exit.unlisted.is_some();
        let sent = |last: &LastClose| last.again && self.closes.contains_key(&last.request);
        if !self.exit.as_ref().is_some_and(bound) && !self.last_close.as_ref().is_some_and(sent) {
            return None;
        }
        if let Some(open) = self.book.position() {
            return Some(Unlisted {
                ticket: self.position_ticket,
                side: open.side,
                left: open.quantity,
            });
        }
        if self.is_unlisted() {
            return self.known_at_press(self.reach());
        }
        let orders = self.unsettled().any(|sent| sent.is_order());
        (self.position_ticket.is_none() && !orders).then_some(Unlisted {
            ticket: None,
            side: Side::Buy,
            left: Decimal::ZERO,
        })
    }

    /// What a press with these limits is for, not listed: it takes no position
    /// opened later. `None` if what the deals leave open was not there then.
    fn known_at_press(&self, reach: Reach) -> Option<Unlisted> {
        let net = self.recon.proof.net();
        let kept = net.min(reach.most).max(reach.least);
        let ticket = self.recon.proof.ticket();
        let other = matches!((reach.ticket, ticket), (Some(then), Some(now)) if then != now);
        let order = ticket.and_then(|ticket| self.ids.order(ticket));
        if other && !order.is_some_and(|id| self.ids.sent.contains(&id)) {
            // Opened since, by no order sent here.
            return None;
        }
        let short = net.is_sign_negative();
        (!kept.is_zero() && kept.is_sign_negative() == short).then(|| Unlisted {
            ticket,
            side: if short { Side::Sell } else { Side::Buy },
            left: kept.abs(),
        })
    }

    /// The answer to a press while only the list is waited for.
    pub(super) fn tell_unlisted(&mut self) -> Vec<VenueEvent> {
        let known = self.known_at_press(self.reach());
        let told = self.exit.as_mut().map(|exit| {
            (exit.unlisted, exit.unlisted_reads) = (known, TELL_AFTER);
            self.recon.revision += 1;
            VenueEvent::Notice(Self::unlisted_notice(exit))
        });
        told.into_iter().collect()
    }

    fn count_unlisted(&mut self) -> Vec<VenueEvent> {
        let Some(exit) = &mut self.exit else {
            return Vec::new();
        };
        if exit.unlisted_reads >= TELL_AFTER {
            return Vec::new();
        }
        exit.unlisted_reads += 1;
        if exit.unlisted_reads < TELL_AFTER {
            return Vec::new();
        }
        self.recon.revision += 1;
        vec![VenueEvent::Notice(Self::unlisted_notice(exit))]
    }

    /// With nothing else on its way and the position just read: `None` if the
    /// waiting exit may go out, else what is to be said.
    pub(super) fn wait_for_the_list(&mut self) -> Option<Vec<VenueEvent>> {
        let missing = self.is_unlisted();
        let known = self.known_at_press(self.exit.as_ref()?.reach);
        let flat = self.recon.proof.net().is_zero();
        let exit = self.exit.as_mut()?;
        let Some(of) = exit.unlisted else {
            if !missing {
                return None;
            }
            exit.unlisted = known;
            return Some(match known {
                Some(_) => self.count_unlisted(),
                None => self.dropped(),
            });
        };
        if of.left.is_zero() || (self.position_ticket.is_none() && !missing) {
            // The deals show that it closed. What is open now came later.
            if !flat {
                return Some(self.dropped());
            }
            self.exit = None;
            return Some(Vec::new());
        }
        if missing {
            return Some(self.count_unlisted());
        }
        let side = self.book.position().map(|open| open.side);
        let same = self.position_ticket == of.ticket && side.is_none_or(|side| side == of.side);
        (!same).then(|| self.dropped())
    }

    fn dropped(&mut self) -> Vec<VenueEvent> {
        let mut events = Vec::new();
        self.drop_exit(&mut events);
        events
    }

    /// `quantity` was dealt on `side`.
    pub(super) fn deal_unlisted(&mut self, side: Side, quantity: Decimal) {
        let last = self.last_close.as_mut().map(|last| &mut last.exit);
        for exit in self.exit.iter_mut().chain(last) {
            if let Some(of) = &mut exit.unlisted {
                of.deal(side, quantity);
            }
        }
    }

    /// Run `send`, the last close of `exit`, and keep `exit` until the answer.
    pub(super) fn send_last(
        &mut self,
        mut exit: WaitingExit,
        send: impl FnOnce(&mut Self) -> Vec<VenueEvent>,
    ) -> Vec<VenueEvent> {
        let request = self.next_request;
        let mut events = send(self);
        let open = self.book.position().map(|open| open.quantity);
        let sent = self.requests.get(&request).map(|sent| &sent.pending);
        if let Some(super::Pending::Close { side, volume, .. }) = sent {
            let most = exit.unlisted.map(|of| of.left);
            if most == Some(*volume) && open > most {
                // The rest came after the press.
                events.push(VenueEvent::Notice(VenueNotice::ExitCut { sent: *volume }));
            }
            let again = exit.unlisted.is_some();
            exit.unlisted = Some(Unlisted {
                ticket: self.position_ticket,
                side: side.opposite(),
                left: *volume,
            });
            self.last_close = Some(LastClose {
                request,
                exit,
                again,
            });
        }
        events
    }

    /// The bridge answered close `request`. Whether it found no position while
    /// nothing shows that it closed: the exit waits again, for the list.
    pub(super) fn close_found_nothing(
        &mut self,
        request: u64,
        reply: &Reply,
    ) -> Option<Vec<VenueEvent>> {
        let last = self.last_close.take_if(|last| last.request == request)?;
        let refused = (reply.error.as_deref()).is_some_and(|error| error.contains(NOT_OPEN));
        let open = self.position_ticket.is_some() || self.is_unlisted();
        if !refused || !open || self.exit.is_some() {
            return None;
        }
        let mut exit = last.exit;
        if self.position_ticket.is_some() {
            // Listed, and not found to be closed: not asked without end.
            exit.not_found += 1;
            if exit.not_found >= TELL_AFTER {
                return None;
            }
        }
        exit.wait_again(self.silence.clock);
        self.exit = Some(exit);
        self.recon.revision += 1;
        Some(Vec::new())
    }

    /// Prove from `net`, the first list that can be read, on. An empty one takes
    /// nothing from a waiting exit whose position was listed before it.
    pub(super) fn prove_from(&mut self, net: Decimal, ticket: Option<u64>) {
        let kept = (self.recon.proof.net(), self.recon.proof.ticket());
        let keeps = net.is_zero() && self.exit_waits();
        let (net, ticket) = if keeps { kept } else { (net, ticket) };
        self.recon.proof = Proof::first(net, ticket);
    }

    /// The own net position by the deals, bought positive, after one more.
    pub(super) fn prove(&mut self, side: Side, quantity: Decimal, order: u64) {
        let known = self.recon.proof.net();
        self.recon.proof.deal(signed(side, quantity), order);
        // One the list was ahead of is off what it listed already.
        if self.recon.proof.net() != known {
            self.deal_unlisted(side, quantity);
        }
    }
}
