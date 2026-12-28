//! An exit whose position the terminal does not list, with no deal that took it
//! off ([`super::proof`]). It ends once the deals show that the position closed,
//! or goes out once that same position is listed again: the same ticket and side,
//! never more than was open at the press.

use quantick_engine::Side;
use quantick_trading::{VenueEvent, VenueNotice};
use rust_decimal::Decimal;

use super::exit::WaitingExit;
use super::{BrokerCore, signed};
use crate::wire::Reply;

/// How many reads without the position, or refusals of its close, before the
/// trader is told: the deal of a real close may come a read or two late.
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

/// The last close of an exit, until the bridge answers it.
#[derive(Debug)]
pub(super) struct LastClose {
    request: u64,
    pub(super) exit: WaitingExit,
}

impl BrokerCore {
    /// The terminal lists no own position, and the deals leave one open.
    pub(super) fn is_unlisted(&self) -> bool {
        self.position_ticket.is_none() && !self.recon.proof.net().is_zero()
    }

    /// The least and the most that may be open, bought positive, by what is
    /// known at a press and still on its way.
    pub(super) fn reach(&self) -> (Decimal, Decimal) {
        let (shown, dealt) = (self.shown_net(), self.recon.proof.net());
        let shown = (self.book.position()).map_or(dealt, |_| shown);
        self.unsettled().fold(
            (shown.min(dealt), shown.max(dealt)),
            |(least, most), sent| match sent.side {
                Side::Buy => (least, most.saturating_add(sent.left)),
                Side::Sell => (least.saturating_sub(sent.left), most),
            },
        )
    }

    /// What to say of an exit that waits for a position not listed.
    fn unlisted_notice(exit: &WaitingExit) -> VenueNotice {
        VenueNotice::ExitUnlisted {
            cancels: exit.orders,
        }
    }

    /// See [`quantick_trading::BrokerVenue::exit_unlisted`].
    #[must_use]
    pub fn exit_unlisted(&self) -> Option<VenueNotice> {
        let exit = self.exit.as_ref();
        exit.filter(|exit| exit.unlisted_reads >= TELL_AFTER && self.is_unlisted())
            .map(Self::unlisted_notice)
    }

    /// The answer to a press while only the list is waited for.
    pub(super) fn tell_unlisted(&mut self) -> Vec<VenueEvent> {
        let told = self.exit.as_mut().map(|exit| {
            exit.unlisted_reads = TELL_AFTER;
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
        vec![VenueEvent::Notice(Self::unlisted_notice(exit))]
    }

    /// With nothing else on its way and the position just read: `None` if the
    /// waiting exit may go out, else what is to be said.
    pub(super) fn wait_for_the_list(&mut self) -> Option<Vec<VenueEvent>> {
        let (missing, net) = (self.is_unlisted(), self.recon.proof.net());
        let ticket = self.recon.proof.ticket();
        let exit = self.exit.as_mut()?;
        let Some(of) = exit.unlisted else {
            if !missing {
                return None;
            }
            let (least, most) = exit.reach;
            let kept = net.min(most).max(least);
            if kept.is_zero() || kept.is_sign_negative() != net.is_sign_negative() {
                // What the deals leave open was not there at the press.
                return Some(self.dropped());
            }
            let side = if net.is_sign_negative() {
                Side::Sell
            } else {
                Side::Buy
            };
            exit.unlisted = Some(Unlisted {
                ticket,
                side,
                left: kept.abs(),
            });
            return Some(self.count_unlisted());
        };
        if of.left.is_zero() || (self.position_ticket.is_none() && !missing) {
            // The deals show that it closed. What is open now is another.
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
        let events = send(self);
        let sent = self.requests.get(&request).map(|sent| &sent.pending);
        if let Some(super::Pending::Close { side, volume, .. }) = sent {
            exit.unlisted = Some(Unlisted {
                ticket: self.position_ticket,
                side: side.opposite(),
                left: *volume,
            });
            self.last_close = Some(LastClose { request, exit });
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
        exit.wait_again(self.silence.clock);
        self.exit = Some(exit);
        Some(self.count_unlisted())
    }

    /// The own net position by the deals, bought positive, after one more.
    pub(super) fn prove(&mut self, side: Side, quantity: Decimal, order: u64) {
        self.recon.proof.deal(signed(side, quantity), order);
        self.deal_unlisted(side, quantity);
    }
}
